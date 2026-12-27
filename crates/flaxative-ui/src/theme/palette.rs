//! The iced theme of the client, built from the generated [`Tokens`].
//!
//! [`Theme`] is the `Theme` type parameter of every view in this crate. It implements iced's
//! application base style and the style catalog of each built-in widget the client uses, so
//! a plain `button("…")` or `text_input(…)` already looks like the Electron app's. The
//! submodules hold the named styles (`button::secondary`, `container::secondary`,
//! `text::muted`, …) to pass to a widget's `.style(…)`.
//!
//! No colour is hand-picked here: every value is a token or derived from tokens the way the
//! web app's CSS derives it (`color-mix`, opacity), except the update button's, which the
//! web app sets in a module rather than the colour system ([`UPDATE_ICON`]).

use std::cell::RefCell;
use std::sync::{Arc, PoisonError, RwLock};

use iced::theme::{self, Base, Mode};
use iced::widget::overlay::menu as iced_menu;
use iced::widget::pick_list as iced_pick_list;
use iced::{Border, Color};

use super::skin::{self, Skin, SkinId};
use super::tokens::{
    COAL, COAL_SATURATION, Colors, DARK, DARK_LEGACY, DARK_LEGACY_SATURATION, DARK_SATURATION,
    LIGHT, LIGHT_SATURATION, Saturation, Tokens,
};

/// One of the four token sets: the base themes of the original's Themes page, "System"
/// resolved ([`ThemeId::resolve`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeId {
    /// [`DARK`], the account's default.
    Dark,
    /// [`DARK_LEGACY`].
    DarkLegacy,
    /// [`COAL`].
    Coal,
    /// [`LIGHT`].
    Light,
}

impl ThemeId {
    /// Every token set, in the order of the original's swatches.
    pub const ALL: [Self; 4] = [Self::Dark, Self::DarkLegacy, Self::Coal, Self::Light];

    /// The token set `choice` (the account's or this machine's theme, spec §6.3) draws with,
    /// `system` being the colour scheme the desktop reports: "System" is Light under a light
    /// scheme and Dark under a dark one or none (the account's default; the original
    /// follows `prefers-color-scheme: light` the same way).
    #[must_use]
    pub const fn resolve(choice: fluxer_proto::Theme, system: Mode) -> Self {
        match choice {
            fluxer_proto::Theme::Dark => Self::Dark,
            fluxer_proto::Theme::DarkLegacy => Self::DarkLegacy,
            fluxer_proto::Theme::Coal => Self::Coal,
            fluxer_proto::Theme::Light => Self::Light,
            fluxer_proto::Theme::System => match system {
                Mode::Light => Self::Light,
                Mode::Dark | Mode::None => Self::Dark,
            },
        }
    }

    /// The generated tokens, at saturation factor 1.
    #[must_use]
    pub const fn tokens(self) -> &'static Tokens {
        match self {
            Self::Dark => &DARK,
            Self::DarkLegacy => &DARK_LEGACY,
            Self::Coal => &COAL,
            Self::Light => &LIGHT,
        }
    }

    /// How the saturation factor changes [`tokens`](Self::tokens): the `*_SATURATION` of the
    /// same theme.
    #[must_use]
    pub const fn saturation(self) -> &'static Saturation {
        match self {
            Self::Dark => &DARK_SATURATION,
            Self::DarkLegacy => &DARK_LEGACY_SATURATION,
            Self::Coal => &COAL_SATURATION,
            Self::Light => &LIGHT_SATURATION,
        }
    }

    /// The name iced is told ([`Base::name`]).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Dark => "Fluxer Dark",
            Self::DarkLegacy => "Fluxer Dark (legacy)",
            Self::Coal => "Fluxer Coal",
            Self::Light => "Fluxer Light",
        }
    }
}

/// The client's theme: a set of design tokens with iced's styling traits on top.
///
/// Built at run time from a [`ThemeId`] and the accessibility saturation factor
/// ([`Theme::new`], [`Theme::for_choice`]); the tokens are held by value because the factor
/// changes them. The shell draws every window with the theme its state picks
/// (`app::app_theme`), and every style here reads the theme it is handed.
///
/// There is deliberately no `Default` impl: it would make `Theme::default()` ambiguous with
/// [`Base::default`] wherever that trait is in scope. Use [`Theme::DARK`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    tokens: Tokens,
    id: ThemeId,
    skin: Option<SkinId>,
    /// Whether a CSS theme takes the corners of everything it does not round itself.
    square: bool,
}

impl Theme {
    /// The dark theme, the web app's default, at saturation factor 1.
    pub const DARK: Theme = Theme::plain(DARK, ThemeId::Dark);

    /// The light theme at saturation factor 1.
    pub const LIGHT: Theme = Theme::plain(LIGHT, ThemeId::Light);

    /// The coal theme at saturation factor 1.
    pub const COAL: Theme = Theme::plain(COAL, ThemeId::Coal);

    /// The legacy dark theme at saturation factor 1.
    pub const DARK_LEGACY: Theme = Theme::plain(DARK_LEGACY, ThemeId::DarkLegacy);

    const fn plain(tokens: Tokens, id: ThemeId) -> Self {
        Self {
            tokens,
            id,
            skin: None,
            square: false,
        }
    }

    /// The theme `id` at saturation factor `saturation` (0 to 1, the accessibility
    /// "Saturation"; clamped, and 1 for a value that is not a number): its generated tokens
    /// with [`Tokens::with_saturation`] applied once, with its own `*_SATURATION`.
    #[must_use]
    pub fn new(id: ThemeId, saturation: f32) -> Self {
        Self::plain(id.tokens().with_saturation(id.saturation(), saturation), id)
    }

    /// This theme with the tokens of the CSS theme `skin`, which takes the corners of what it
    /// does not round itself when `square`.
    pub(super) const fn wearing(self, tokens: Tokens, skin: SkinId, square: bool) -> Self {
        Self {
            tokens,
            id: self.id,
            skin: Some(skin),
            square,
        }
    }

    /// The corner radius of something the client draws with `radius`: for what no style of a
    /// built-in widget describes, a picture for one ([`view_corner`]).
    #[must_use]
    pub const fn corner(&self, radius: f32) -> f32 {
        if self.square { 0.0 } else { radius }
    }

    /// The result of the style function `style`, without its corners when the CSS theme takes
    /// them.
    pub(super) fn cornered<S: Corners>(&self, style: impl FnOnce() -> S) -> S {
        if !self.square {
            return style();
        }
        let (mut style, own) = skin::noting_corners(style);
        if !own {
            style.square();
        }
        style
    }

    /// The CSS theme drawn over this one.
    #[must_use]
    pub fn skin(&self) -> Option<Arc<Skin>> {
        Skin::find(self.skin?)
    }

    /// The theme of `choice` under the reported `system` scheme ([`ThemeId::resolve`]), at
    /// saturation factor `saturation` ([`Theme::new`]).
    #[must_use]
    pub fn for_choice(choice: fluxer_proto::Theme, system: Mode, saturation: f32) -> Self {
        Self::new(ThemeId::resolve(choice, system), saturation)
    }

    /// Which token set this is.
    #[must_use]
    pub const fn id(&self) -> ThemeId {
        self.id
    }

    /// The design tokens this theme is built from.
    #[must_use]
    pub const fn tokens(&self) -> &Tokens {
        &self.tokens
    }

    /// Shorthand for `self.tokens().colors`.
    #[must_use]
    pub const fn colors(&self) -> &Colors {
        &self.tokens.colors
    }
}

/// The theme the main window draws with, for what draws outside it (the in-game overlay's
/// renderer, on its own thread). Process-wide, as the windows are.
static MAIN_WINDOW: RwLock<Theme> = RwLock::new(Theme::DARK);

/// The theme the main window draws with: the last one [`set_main_window_theme`] published
/// (the shell does at start and on every change), [`Theme::DARK`] before.
#[must_use]
pub fn main_window_theme() -> Theme {
    *MAIN_WINDOW.read().unwrap_or_else(PoisonError::into_inner)
}

/// Publishes `theme` as the main window's ([`main_window_theme`]). The shell calls it.
pub fn set_main_window_theme(theme: Theme) {
    *MAIN_WINDOW.write().unwrap_or_else(PoisonError::into_inner) = theme;
}

thread_local! {
    /// The theme of the views being built on this thread ([`view_theme`]).
    static VIEW: RefCell<Theme> = const { RefCell::new(Theme::DARK) };
}

/// The theme the view being built on this thread will be drawn with.
///
/// A colour normally comes from the theme a style function or a widget's `draw` is handed.
/// A few colours are fixed when the view is built, because iced takes them as values there:
/// the spans of rich text, colours written into an SVG document, and a colour handed down
/// to a widget as a plain value (an avatar's surround). Those read this. The shell sets it
/// to the theme of the frame before it builds the view, the offscreen renderer when it is
/// given a theme ([`crate::testing::Offscreen::set_theme`]), [`Theme::DARK`] otherwise.
#[must_use]
pub fn view_theme() -> Theme {
    VIEW.with_borrow(|theme| *theme)
}

/// A colour of [`view_theme`]'s tokens, without copying the theme.
pub fn view_color(pick: impl FnOnce(&Colors) -> Color) -> Color {
    VIEW.with_borrow(|theme| pick(theme.colors()))
}

/// [`Theme::corner`] of [`view_theme`], for a picture: iced takes its radius as a value.
#[must_use]
pub fn view_corner(radius: f32) -> f32 {
    VIEW.with_borrow(|theme| theme.corner(radius))
}

/// `--message-line-height` of [`view_theme`]: a line of 16 px message text. A paragraph's
/// layout is made when the view is built, not when it is drawn.
#[must_use]
pub fn view_message_line() -> f32 {
    VIEW.with_borrow(|theme| theme.tokens().layout.message_line_height)
}

/// Makes `theme` the [`view_theme`] of this thread.
pub fn set_view_theme(theme: Theme) {
    VIEW.with_borrow_mut(|view| *view = theme);
}

// Settings plan Task 12: what the desktop's colour scheme was last reported as, for the
// Themes page's "System" swatch (its colour and tooltip follow the scheme whatever theme is
// chosen).
thread_local! {
    /// The scheme of the views being built on this thread ([`view_scheme`]).
    static VIEW_SCHEME: std::cell::Cell<Option<Mode>> = const { std::cell::Cell::new(None) };
}

/// The desktop's colour scheme as the shell last heard it, for the view being built on this
/// thread: `None` while nothing has reported one (Linux today, #1201). The shell sets it with
/// [`set_view_scheme`] before it builds the view, as [`set_view_theme`].
#[must_use]
pub fn view_scheme() -> Option<Mode> {
    VIEW_SCHEME.get()
}

/// Makes `scheme` the [`view_scheme`] of this thread.
pub fn set_view_scheme(scheme: Option<Mode>) {
    VIEW_SCHEME.set(scheme);
}

/// The swatches of Settings → Themes (`ThemeSelector.tsx:82-133`): each base theme's own
/// colour, the same whatever theme the page is drawn with, as the original writes them out.
pub mod swatch {
    use iced::Color;

    /// The System swatch's icon on a light swatch (`ThemeButton.tsx:62`, `#000000`).
    pub const ICON_ON_LIGHT: Color = Color::BLACK;
    /// On a dark one (`#ffffff`).
    pub const ICON_ON_DARK: Color = Color::WHITE;
    /// `.themeButtonDark { border-color: white }` (`ThemeSelector.module.css:31-33`).
    pub const DARK_BORDER: Color = Color::WHITE;

    /// The swatch of `theme` (System: as the desktop prefers, `system_dark`), with the
    /// saturation factor applied where the original's colour has
    /// `calc(N% * var(--saturation-factor))`.
    #[must_use]
    pub fn color(theme: fluxer_proto::Theme, system_dark: bool, saturation: f32) -> Color {
        use fluxer_proto::Theme as T;
        let factor = if saturation.is_nan() {
            1.0
        } else {
            saturation.clamp(0.0, 1.0)
        };
        // (hue, saturation %, lightness %, whether the factor applies).
        let (h, s, l, scaled) = match theme {
            T::Dark => (258.0, 10.0, 12.04, true),
            T::DarkLegacy => (220.0, 13.0, 11.18, true),
            T::Coal => (258.0, 10.0, 2.0, false),
            T::Light => (220.0, 10.0, 98.5, false),
            T::System if system_dark => (258.0, 10.0, 5.0, true),
            T::System => (220.0, 10.0, 98.5, false),
        };
        let s = if scaled { s * factor } else { s };
        hsl(h, s / 100.0, l / 100.0)
    }

    /// CSS `hsl()` in sRGB (CSS Color 4, "Converting HSL colors to sRGB").
    fn hsl(h: f32, s: f32, l: f32) -> Color {
        let f = |n: f32| {
            let k = (n + h / 30.0) % 12.0;
            let a = s * l.min(1.0 - l);
            l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
        };
        Color::from_rgb(f(0.0), f(8.0), f(4.0))
    }
}

impl Base for Theme {
    fn default(_preference: Mode) -> Self {
        // The account's default theme is Dark whatever the OS prefers, as in the web app.
        // The shell always names a theme, so iced asks this only before it has one.
        Self::DARK
    }

    fn mode(&self) -> Mode {
        match self.id {
            ThemeId::Light => Mode::Light,
            ThemeId::Dark | ThemeId::DarkLegacy | ThemeId::Coal => Mode::Dark,
        }
    }

    fn base(&self) -> theme::Style {
        let background = self.colors().background_primary;
        theme::Style {
            background_color: self.skin().map_or(background, |skin| skin.canvas()),
            text_color: self.colors().text_primary,
        }
    }

    fn palette(&self) -> Option<theme::Palette> {
        let colors = self.colors();
        Some(theme::Palette {
            background: colors.background_primary,
            text: colors.text_primary,
            primary: colors.brand_primary,
            success: colors.status_online,
            warning: colors.status_warning,
            danger: colors.status_danger,
        })
    }

    fn name(&self) -> &str {
        self.id.name()
    }
}

/// The update button's glyph, `--channel-header-update-icon-color: #22c55e`
/// (`fork:fluxer_app/src/features/channel/components/ChannelHeader.module.css:9`). Not a
/// theme token: `cargo xtask gen-theme` reads the colour system, and this variable is set
/// in the header's own module.
pub const UPDATE_ICON: Color = GREEN_500;
/// The same in the call view's header, `--channel-header-update-icon-color: #fff`
/// (`fork:fluxer_app/src/features/voice/components/VoiceCallView.module.css:1006`).
pub const UPDATE_ICON_CALL: Color = Color::WHITE;

// Colours that are the same in every theme. The original writes these out in a component's
// own CSS module (or as `rgba()` in a shadow) instead of reading the colour system, so its
// light and coal themes draw them unchanged; each says where it comes from.

/// A shadow's colour: black at `alpha`. The original's shadows are `rgba(0, 0, 0, …)` in
/// every theme (`--shadow-*` of `GenerateColorSystem.ts:508-511`, and the components' own).
#[must_use]
pub const fn shadow(alpha: f32) -> Color {
    Color::from_rgba(0.0, 0.0, 0.0, alpha)
}

/// A veil of black at `alpha` over a picture, a video or the window: a modal's backdrop
/// (`Modal.module.css:40`, [`BACKDROP`]), the dimming over a stream preview or a GIF. Black
/// in every theme, as in the original.
#[must_use]
pub const fn scrim(alpha: f32) -> Color {
    Color::from_rgba(0.0, 0.0, 0.0, alpha)
}

/// A veil of white at `alpha` over a picture, where the light theme lightens instead of
/// darkening (the GIF picker's tiles, `GifPicker.module.css:432-438`).
#[must_use]
pub const fn light_scrim(alpha: f32) -> Color {
    Color::from_rgba(1.0, 1.0, 1.0, alpha)
}

/// `.backdrop { background: rgba(0, 0, 0, 0.35) }` (`Modal.module.css:40`): behind every
/// modal, in every theme.
pub const BACKDROP: Color = scrim(0.35);

/// White at `alpha`, for what is drawn on a surface that is dark in every theme: the call
/// view (`VoiceCallView.module.css` sets its own `--voice-*` colours), the incoming call card
/// (`IncomingCallUI.module.css`), the media viewer and the controls over pictures and video.
#[must_use]
pub const fn on_dark(alpha: f32) -> Color {
    Color::from_rgba(1.0, 1.0, 1.0, alpha)
}

/// White at `alpha` where the original writes white out in a module whatever the theme
/// (`PremiumUpsellBanner.module.css:36-39`, the `rgba(255, 255, 255, 0.04)` fallback of
/// `VoiceActivityCard.module.css:10`), so it is the same in the light theme too.
#[must_use]
pub const fn white(alpha: f32) -> Color {
    Color::from_rgba(1.0, 1.0, 1.0, alpha)
}

/// A colour the server sends as `0xRRGGBB` (a role's, an embed's), drawn as sent in every
/// theme: the original's `int2rgb` (`ColorUtils.ts:41-50`) applies no theme rule to role or
/// author colours, on a light background either. 0 is "no colour" to the callers, which
/// check it first ([`NO_ROLE_COLOR`] or a token).
#[must_use]
pub const fn server_color(value: u32) -> Color {
    let [_, r, g, b] = value.to_be_bytes();
    Color::from_rgb8(r, g, b)
}

/// `int2rgb(0)`, `rgb(219, 222, 225)` (`ColorUtils.ts:42-45`): a role without a colour, as
/// its dot and pill draw it, in every theme.
pub const NO_ROLE_COLOR: Color = Color::from_rgb8(219, 222, 225);

/// Tailwind's `green-500`, `#22c55e`, which the original's modules write out: the speaking
/// ring (`outline-color`), the join and follow icons of system messages, the "low"
/// verification level, the update button ([`UPDATE_ICON`]).
pub const GREEN_500: Color = Color::from_rgb8(0x22, 0xc5, 0x5e);
/// `--focus-primary: #00b0f4`, the focus ring's colour, the same in every theme
/// (`app/globals.css:343`, `:root`): the composer's ring of "Show focus ring on chat text area"
/// (Settings plan Task 19, `widgets::focus_ring`).
pub const FOCUS_PRIMARY: Color = Color::from_rgb8(0x00, 0xb0, 0xf4);
/// Tailwind's `red-500`, `#ef4444`, written out: a moderator's mute and deafen icons, the
/// recipient-remove icon, a failed upload, the "highest" verification level.
pub const RED_500: Color = Color::from_rgb8(0xef, 0x44, 0x44);
/// Tailwind's `gray-500`, `rgb(107 114 128)`: the original's switch track when off
/// (`FormSwitch.module.css:63`).
pub const GRAY_500: Color = Color::from_rgb8(107, 114, 128);
/// Tailwind's `red-400`, `#f87171`: the camera preview's error text, on its dark overlay.
pub const RED_400: Color = Color::from_rgb(248.0 / 255.0, 113.0 / 255.0, 113.0 / 255.0);
/// Tailwind's `amber-500`, `#f59e0b`, and `orange-500`, `#f97316`: the "medium" and "high"
/// verification levels (`colorizeLabel`).
pub const AMBER_500: Color = Color::from_rgb8(0xf5, 0x9e, 0x0b);
pub const ORANGE_500: Color = Color::from_rgb8(0xf9, 0x73, 0x16);
/// Tailwind's `yellow-500`, `#eab308`: the external link warning's icon.
pub const YELLOW_500: Color = Color::from_rgb(
    0xea as f32 / 255.0,
    0xb3 as f32 / 255.0,
    0x08 as f32 / 255.0,
);
/// Tailwind's `blue-400`, `rgb(96 165 250)`: the reply bar's mention toggle when on.
pub const BLUE_400: Color = Color::from_rgb8(96, 165, 250);
/// Tailwind's `gray-600`, `rgb(75 85 99)`: an invite card's loading skeleton.
pub const GRAY_600: Color = Color::from_rgb(75.0 / 255.0, 85.0 / 255.0, 99.0 / 255.0);
/// `--message-mention-color: rgb(234 197 50)` and `--message-mention-bg` at 10 %
/// (`Message.module.css:8-9`): a message that mentions the user, in every theme.
pub const MESSAGE_MENTION: Color = Color::from_rgb8(234, 197, 50);
pub const MESSAGE_MENTION_BG: Color = Color::from_rgba8(234, 197, 50, 0.1);
/// `--message-reply-bg: rgb(59 130 246 / 0.1)` (`Message.module.css:12`): the message
/// jumped to.
pub const MESSAGE_REPLY_BG: Color = Color::from_rgba8(59, 130, 246, 0.1);
/// `#e2e4e9`: the "SPOILER" label on a spoilered upload's dark cover
/// (`ChannelAttachmentArea.module.css`).
pub const SPOILER_LABEL: Color = Color::from_rgb8(0xe2, 0xe4, 0xe9);
/// `rgb(3 3 4 / 0.86)`: the group of buttons over an embedded video
/// (`EmbedYouTube.module.css`, `.buttonGroup`).
pub const VIDEO_BUTTON_GROUP: Color = Color::from_rgba8(3, 3, 4, 0.86);
/// `rgb(244 246 248 / 0.72)`, `--picker-source-card-muted`, and `#111`, the text of a
/// preview's action on its white pill (`.previewAction`): the screen-share picker's cards are black in every theme
/// (`ScreenSharePickerModal.module.css:7-10`).
pub const PICKER_CARD_MUTED: Color =
    Color::from_rgba(244.0 / 255.0, 246.0 / 255.0, 248.0 / 255.0, 0.72);
pub const PICKER_PILL_TEXT: Color = Color::from_rgb(17.0 / 255.0, 17.0 / 255.0, 17.0 / 255.0);

/// The call view's own colours (`VoiceCallView.module.css:4-8` and the control bar's
/// `--vc-*`), which it sets on itself rather than reading the colour system: the call view
/// is dark in every theme. With [`on_dark`] and [`scrim`] for its translucent whites and
/// blacks.
pub mod voice_call {
    use iced::Color;

    use super::{on_dark, scrim};

    /// `--voice-surface-0: #0d0d0f`.
    pub const SURFACE_0: Color = Color::from_rgb(13.0 / 255.0, 13.0 / 255.0, 15.0 / 255.0);
    /// `--voice-surface-2: #1c1c1e`.
    pub const SURFACE_2: Color = Color::from_rgb(28.0 / 255.0, 28.0 / 255.0, 30.0 / 255.0);
    /// `--voice-surface-3: #232326`.
    pub const SURFACE_3: Color = Color::from_rgb(35.0 / 255.0, 35.0 / 255.0, 38.0 / 255.0);
    /// `.streamPreviewUnavailableSurface`: `color-mix(in srgb, --voice-surface-4 80%,
    /// --voice-surface-0)` with `--voice-surface-4: #2a2a2d`.
    pub const PREVIEW_UNAVAILABLE: Color =
        Color::from_rgb(36.2 / 255.0, 36.2 / 255.0, 39.0 / 255.0);
    /// `--voice-text-muted`.
    pub const TEXT_MUTED: Color = on_dark(0.72);
    /// `--voice-hud-material-border`.
    pub const HUD_BORDER: Color = on_dark(0.1);
    /// `--voice-overlay-strong: rgba(0, 0, 0, 0.78)`.
    pub const OVERLAY_STRONG: Color = scrim(0.78);
    /// `#111`: a hovered button of the call view's black material (`.focusMembersToggle:hover`,
    /// the tile menu, the corner buttons).
    pub const MATERIAL_HOVER: Color = Color::from_rgb8(0x11, 0x11, 0x11);
    /// `--vc-danger: #ff453a`, `--vc-danger-bg`, `--vc-danger-bg-hover`.
    pub const DANGER: Color = Color::from_rgb(1.0, 69.0 / 255.0, 58.0 / 255.0);
    pub const DANGER_BG: Color = Color::from_rgba(1.0, 69.0 / 255.0, 58.0 / 255.0, 0.16);
    pub const DANGER_BG_HOVER: Color = Color::from_rgba(1.0, 69.0 / 255.0, 58.0 / 255.0, 0.24);
    /// `--vc-danger-solid: #ff3b30`.
    pub const DANGER_SOLID: Color = Color::from_rgb(1.0, 59.0 / 255.0, 48.0 / 255.0);
    /// `--vc-success: #30d158`, `--vc-success-bg`, `--vc-success-bg-hover`.
    pub const SUCCESS: Color = Color::from_rgb(48.0 / 255.0, 209.0 / 255.0, 88.0 / 255.0);
    pub const SUCCESS_BG: Color = Color::from_rgba(48.0 / 255.0, 209.0 / 255.0, 88.0 / 255.0, 0.16);
    pub const SUCCESS_BG_HOVER: Color =
        Color::from_rgba(48.0 / 255.0, 209.0 / 255.0, 88.0 / 255.0, 0.24);
    /// `.liveBadge { background-color: rgb(220 38 38) }`, on the call view and in the sidebar
    /// alike.
    pub const LIVE_RED: Color = Color::from_rgb(220.0 / 255.0, 38.0 / 255.0, 38.0 / 255.0);
}

/// The incoming call card's own colours (`IncomingCallUI.module.css:12-33`), dark in every
/// theme.
pub mod incoming_call {
    use iced::Color;

    /// `--ic-surface-top: #2c2c2e`.
    pub const SURFACE_TOP: Color = Color::from_rgb(44.0 / 255.0, 44.0 / 255.0, 46.0 / 255.0);
    /// `--ic-surface-bottom: #1c1c1e`.
    pub const SURFACE_BOTTOM: Color = Color::from_rgb(28.0 / 255.0, 28.0 / 255.0, 30.0 / 255.0);
    /// `--ic-text-secondary: rgba(235, 235, 245, 0.55)`.
    pub const TEXT_SECONDARY: Color =
        Color::from_rgba(235.0 / 255.0, 235.0 / 255.0, 245.0 / 255.0, 0.55);
    /// `--ic-text-action: rgba(235, 235, 245, 0.7)`.
    pub const TEXT_ACTION: Color =
        Color::from_rgba(235.0 / 255.0, 235.0 / 255.0, 245.0 / 255.0, 0.7);
    /// `--ic-drag-pill-color: rgba(235, 235, 245, 0.28)`.
    pub const PILL: Color = Color::from_rgba(235.0 / 255.0, 235.0 / 255.0, 245.0 / 255.0, 0.28);
    /// `--ic-accept-bg: #34c759`, `--ic-accept-bg-hover: #30d158`.
    pub const ACCEPT_BG: Color = Color::from_rgb(52.0 / 255.0, 199.0 / 255.0, 89.0 / 255.0);
    pub const ACCEPT_BG_HOVER: Color = Color::from_rgb(48.0 / 255.0, 209.0 / 255.0, 88.0 / 255.0);
    /// `--ic-reject-bg: #ff3b30`, `--ic-reject-bg-hover: #ff453a`.
    pub const REJECT_BG: Color = Color::from_rgb(1.0, 59.0 / 255.0, 48.0 / 255.0);
    pub const REJECT_BG_HOVER: Color = Color::from_rgb(1.0, 69.0 / 255.0, 58.0 / 255.0);
}

/// `#0f1014`, the dark of the "Profile type" selector's acronym disc
/// (`ProfileTypeSelector.module.css:45-54`, `.guildAvatarPlaceholder`), mixed 80 % with
/// `--background-header-secondary` (`widgets::form::ChoicePicture::Acronym`).
pub const ACRONYM_DISC_DARK: Color = Color::from_rgb(
    0x0f as f32 / 255.0,
    0x10 as f32 / 255.0,
    0x14 as f32 / 255.0,
);

/// The translucent tint of a list's row: `--background-modifier-selected`, else
/// `--background-modifier-hover` while it is hovered.
#[must_use]
pub fn row_tint(theme: &Theme, selected: bool, hovered: bool) -> Option<Color> {
    let colors = theme.colors();
    if selected {
        Some(colors.background_modifier_selected)
    } else {
        hovered.then_some(colors.background_modifier_hover)
    }
}

/// CSS `color-mix(in srgb, a <100 - percent_b>%, b <percent_b>%)` for opaque colours.
pub fn mix(a: Color, b: Color, percent_b: f32) -> Color {
    let t = (percent_b / 100.0).clamp(0.0, 1.0);
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    Color {
        r: lerp(a.r, b.r),
        g: lerp(a.g, b.g),
        b: lerp(a.b, b.b),
        a: lerp(a.a, b.a),
    }
}

/// A 1 px border of `color` with corner radius `radius`.
fn outline(color: Color, radius: f32) -> Border {
    Border {
        color,
        width: 1.0,
        radius: radius.into(),
    }
}

/// The style of a widget whose corners a CSS theme can take away.
pub(super) trait Corners {
    fn square(&mut self) {}
}

macro_rules! corners {
    ($($module:ident),+ $(,)?) => {$(
        impl Corners for iced::widget::$module::Style {
            fn square(&mut self) {
                self.border.radius = 0.0.into();
            }
        }
    )+};
}

corners!(
    container,
    progress_bar,
    button,
    text_input,
    text_editor,
    checkbox,
    pick_list
);

impl Corners for iced_menu::Style {
    fn square(&mut self) {
        self.border.radius = 0.0.into();
    }
}

impl Corners for iced::widget::rule::Style {
    fn square(&mut self) {
        self.radius = 0.0.into();
    }
}

impl Corners for iced::widget::float::Style {
    fn square(&mut self) {
        self.shadow_border_radius = 0.0.into();
    }
}

impl Corners for iced::widget::toggler::Style {
    fn square(&mut self) {
        self.border_radius = Some(0.0.into());
    }
}

// Scrollbars and the parts of a slider are not elements in CSS, so a rule for every element
// does not reach them.
impl Corners for iced::widget::scrollable::Style {
    fn square(&mut self) {
        self.container.square();
    }
}

impl Corners for iced::widget::slider::Style {}
impl Corners for iced::widget::radio::Style {}
impl Corners for iced::widget::text::Style {}
impl Corners for iced::widget::svg::Style {}
impl Corners for iced::widget::table::Style {}

/// Catalog for widgets whose style does not depend on a status.
macro_rules! plain_catalogs {
    ($($module:ident => $default:path),+ $(,)?) => {$(
        impl iced::widget::$module::Catalog for Theme {
            type Class<'a> = iced::widget::$module::StyleFn<'a, Self>;

            fn default<'a>() -> Self::Class<'a> {
                Box::new($default)
            }

            fn style(&self, class: &Self::Class<'_>) -> iced::widget::$module::Style {
                self.cornered(|| class(self))
            }
        }
    )+};
}

/// Catalog for widgets styled per interaction status.
macro_rules! status_catalogs {
    ($($module:ident => $default:path),+ $(,)?) => {$(
        impl iced::widget::$module::Catalog for Theme {
            type Class<'a> = iced::widget::$module::StyleFn<'a, Self>;

            fn default<'a>() -> Self::Class<'a> {
                Box::new($default)
            }

            fn style(
                &self,
                class: &Self::Class<'_>,
                status: iced::widget::$module::Status,
            ) -> iced::widget::$module::Style {
                self.cornered(|| class(self, status))
            }
        }
    )+};
}

plain_catalogs! {
    text => text::default,
    container => container::transparent,
    rule => rule::default,
    progress_bar => progress_bar::default,
    // The message hover bar floats over its row (Text chat 29); no shadow.
    float => float::default,
    // A CSV file's preview (#377).
    table => table::default,
}

status_catalogs! {
    button => button::primary,
    text_input => text_input::default,
    text_editor => text_editor::default,
    scrollable => scrollable::default,
    svg => svg::default,
    checkbox => checkbox::default,
    toggler => toggler::default,
    radio => radio::default,
    slider => slider::default,
}

// `pick_list::Catalog` and `menu::Catalog` both have a `Class`, so these two are spelled out.
impl iced_menu::Catalog for Theme {
    type Class<'a> = iced_menu::StyleFn<'a, Self>;

    fn default<'a>() -> iced_menu::StyleFn<'a, Self> {
        Box::new(menu::default)
    }

    fn style(&self, class: &iced_menu::StyleFn<'_, Self>) -> iced_menu::Style {
        self.cornered(|| class(self))
    }
}

impl iced_pick_list::Catalog for Theme {
    type Class<'a> = iced_pick_list::StyleFn<'a, Self>;

    fn default<'a>() -> iced_pick_list::StyleFn<'a, Self> {
        Box::new(pick_list::default)
    }

    fn style(
        &self,
        class: &iced_pick_list::StyleFn<'_, Self>,
        status: iced_pick_list::Status,
    ) -> iced_pick_list::Style {
        self.cornered(|| class(self, status))
    }
}

/// Text styles.
pub mod text {
    use iced::widget::text::Style;

    use super::Theme;

    /// Inherits the colour of the surrounding container (ultimately `text_primary`).
    pub fn default(_theme: &Theme) -> Style {
        Style { color: None }
    }

    /// `--text-secondary`.
    pub fn secondary(theme: &Theme) -> Style {
        Style {
            color: Some(theme.colors().text_secondary),
        }
    }

    /// `--text-tertiary`: labels and less important text.
    pub fn muted(theme: &Theme) -> Style {
        Style {
            color: Some(theme.colors().text_tertiary),
        }
    }

    /// `--text-link`.
    pub fn link(theme: &Theme) -> Style {
        Style {
            color: Some(theme.colors().text_link),
        }
    }

    /// `--status-danger`: inline errors.
    pub fn danger(theme: &Theme) -> Style {
        Style {
            color: Some(theme.colors().status_danger),
        }
    }
}

/// Container styles: the app's surfaces.
pub mod container {
    use iced::Color;
    use iced::widget::container::Style;

    use super::Theme;

    fn surface(background: Color, text: Color) -> Style {
        Style {
            background: Some(background.into()),
            text_color: Some(text),
            ..Style::default()
        }
    }

    /// No background; content inherits its colours.
    pub fn transparent(_theme: &Theme) -> Style {
        Style::default()
    }

    /// `--background-primary`: the window and the guild rail.
    pub fn primary(theme: &Theme) -> Style {
        let colors = theme.colors();
        surface(colors.background_primary, colors.text_primary)
    }

    /// `--background-secondary`: the channel sidebar and the member list.
    pub fn secondary(theme: &Theme) -> Style {
        let colors = theme.colors();
        surface(colors.background_secondary, colors.text_primary)
    }

    /// `--background-secondary-alt`: the chat area.
    pub fn secondary_alt(theme: &Theme) -> Style {
        let colors = theme.colors();
        surface(colors.background_secondary_alt, colors.text_chat)
    }

    /// `--background-tertiary`: raised elements such as cards and popouts.
    pub fn tertiary(theme: &Theme) -> Style {
        let colors = theme.colors();
        surface(colors.background_tertiary, colors.text_primary)
    }

    /// [`super::form_surface`] under `--text-primary`: the settings sidebar
    /// (`--settings-surface-background`).
    pub fn form_surface(theme: &Theme) -> Style {
        surface(super::form_surface(theme), theme.colors().text_primary)
    }

    /// [`super::settings_content`]: the settings page beside its sidebar.
    pub fn settings_content(theme: &Theme) -> Style {
        surface(super::settings_content(theme), theme.colors().text_primary)
    }

    /// `--background-channel-header`: the header bar.
    pub fn header(theme: &Theme) -> Style {
        let colors = theme.colors();
        surface(colors.background_channel_header, colors.text_primary)
    }

    /// A row of the DM list or of the member list: [`super::row_tint`] with round corners.
    pub fn list_row(theme: &Theme, selected: bool, hovered: bool) -> Style {
        Style {
            background: super::row_tint(theme, selected, hovered).map(Into::into),
            border: iced::border::rounded(theme.tokens().radii.md),
            ..Style::default()
        }
    }
}

/// Button styles, after `fork:fluxer_app/src/features/ui/button/Button.module.css`.
pub mod button {
    use flaxative_core::theme_css::{Part, States};
    use iced::widget::button::{Status, Style};
    use iced::{Background, Color};

    use super::{Theme, mix, outline};
    use crate::theme::skin;

    /// The web app dims disabled buttons with `opacity: 0.5`.
    const DISABLED_OPACITY: f32 = 0.5;

    /// `.button:disabled { opacity: 0.5 }` (`Button.module.css:38-42`). The original fades the
    /// whole button, so its text ends up half way between its colour and the page, not
    /// between its colour and the faded fill. Here the fill and the border are faded; the text
    /// is faded the same way in the dark themes (as before), and in the light theme, where
    /// the pale fill would wash a pale text out (#1209), it is its colour mixed half with
    /// `--background-primary`, the page under it, as the original's group opacity gives.
    fn dimmed(theme: &Theme, style: Style) -> Style {
        let text_color = if super::is_light(theme) {
            mix(
                style.text_color,
                theme.colors().background_primary,
                DISABLED_OPACITY * 100.0,
            )
        } else {
            style.text_color.scale_alpha(DISABLED_OPACITY)
        };
        Style {
            background: style.background.map(|background| match background {
                Background::Color(color) => color.scale_alpha(DISABLED_OPACITY).into(),
                other => other,
            }),
            text_color,
            border: style
                .border
                .color(style.border.color.scale_alpha(DISABLED_OPACITY)),
            ..style
        }
    }

    fn filled(theme: &Theme, background: Color, border: Color, text: Color) -> Style {
        Style {
            background: Some(background.into()),
            text_color: text,
            border: outline(border, theme.tokens().radii.lg),
            ..Style::default()
        }
    }

    /// `.button.primary`: brand fill.
    pub fn primary(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let text = colors.brand_primary_fill;
        let idle = filled(
            theme,
            colors.brand_primary,
            mix(colors.brand_primary, Color::WHITE, 18.0),
            text,
        );
        match status {
            Status::Active => idle,
            Status::Hovered => filled(
                theme,
                colors.brand_secondary,
                mix(colors.brand_secondary, Color::WHITE, 16.0),
                text,
            ),
            Status::Pressed => Style {
                background: Some(colors.brand_primary_pressed.into()),
                ..idle
            },
            Status::Disabled => dimmed(theme, idle),
        }
    }

    /// `.button.secondary`: neutral translucent fill. Its text is `--button-secondary-text`,
    /// and `--button-ghost-text` in the light theme, hovered too
    /// (`Button.module.css:141-143,153-157`).
    pub fn secondary(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let light = super::is_light(theme);
        let dressed =
            |states, native| skin::dressed_button(theme, Part::SecondaryButton, states, native);
        let idle = filled(
            theme,
            colors.button_secondary_fill,
            colors.background_modifier_accent,
            if light {
                colors.button_ghost_text
            } else {
                colors.button_secondary_text
            },
        );
        match status {
            Status::Active => dressed(States::NONE, idle),
            Status::Hovered | Status::Pressed => dressed(
                States::HOVER,
                Style {
                    background: Some(colors.button_secondary_active_fill.into()),
                    text_color: if light {
                        colors.button_ghost_text
                    } else {
                        colors.button_secondary_active_text
                    },
                    ..idle
                },
            ),
            Status::Disabled => dimmed(theme, dressed(States::NONE, idle)),
        }
    }

    /// `.button.danger-primary`: destructive actions.
    pub fn danger(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let idle = filled(
            theme,
            colors.button_danger_fill,
            colors.button_danger_fill,
            colors.button_danger_text,
        );
        match status {
            Status::Active => idle,
            Status::Hovered | Status::Pressed => filled(
                theme,
                colors.button_danger_active_fill,
                colors.button_danger_active_fill,
                colors.button_danger_text,
            ),
            Status::Disabled => dimmed(theme, idle),
        }
    }

    /// No fill until hovered: icon buttons, list rows, links.
    pub fn ghost(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let idle = Style {
            background: None,
            text_color: colors.control_button_normal_text,
            border: outline(Color::TRANSPARENT, theme.tokens().radii.md),
            ..Style::default()
        };
        match status {
            Status::Active => idle,
            Status::Hovered => Style {
                background: Some(colors.background_modifier_hover.into()),
                text_color: colors.control_button_hover_text,
                ..idle
            },
            Status::Pressed => Style {
                background: Some(colors.background_modifier_selected.into()),
                text_color: colors.control_button_active_text,
                ..idle
            },
            Status::Disabled => dimmed(theme, idle),
        }
    }
}

/// Single-line text input styles.
pub mod text_input {
    use flaxative_core::theme_css::{Part, States};
    use iced::Color;
    use iced::widget::container;
    use iced::widget::text_input::{Status, Style};

    use super::{Theme, outline};
    use crate::theme::skin;

    /// A field on `--background-textarea` with the theme's border colours.
    pub fn default(theme: &Theme, status: Status) -> Style {
        let native = native(theme, status);
        let states = match status {
            Status::Active | Status::Disabled => States::NONE,
            Status::Hovered => States::HOVER,
            Status::Focused { .. } => States::FOCUS,
        };
        let dressed = skin::dressed(
            theme,
            Part::Input,
            states,
            container::Style {
                text_color: Some(native.value),
                background: Some(native.background),
                border: native.border,
                ..container::Style::default()
            },
        );
        Style {
            background: dressed.background.unwrap_or(Color::TRANSPARENT.into()),
            border: dressed.border,
            value: dressed.text_color.unwrap_or(native.value),
            ..native
        }
    }

    fn native(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let radius = theme.tokens().radii.lg;
        let idle = Style {
            background: colors.background_textarea.into(),
            border: outline(colors.border_color, radius),
            icon: colors.text_tertiary,
            placeholder: colors.text_tertiary_muted,
            value: colors.text_primary,
            selection: colors.text_selection,
        };
        match status {
            Status::Active => idle,
            Status::Hovered => Style {
                border: outline(colors.border_color_hover, radius),
                ..idle
            },
            Status::Focused { .. } => Style {
                border: outline(colors.border_color_focus, radius),
                ..idle
            },
            Status::Disabled => Style {
                value: colors.text_tertiary,
                ..idle
            },
        }
    }
}

/// Multi-line text editor styles.
pub mod text_editor {
    use iced::widget::text_editor::{Status, Style};

    use super::{Theme, outline};

    /// Same look as [`super::text_input::default`].
    pub fn default(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let radius = theme.tokens().radii.lg;
        let idle = Style {
            background: colors.background_textarea.into(),
            border: outline(colors.border_color, radius),
            placeholder: colors.text_tertiary_muted,
            value: colors.text_primary,
            selection: colors.text_selection,
        };
        match status {
            Status::Active => idle,
            Status::Hovered => Style {
                border: outline(colors.border_color_hover, radius),
                ..idle
            },
            Status::Focused { .. } => Style {
                border: outline(colors.border_color_focus, radius),
                ..idle
            },
            Status::Disabled => Style {
                value: colors.text_tertiary,
                ..idle
            },
        }
    }
}

/// Scrollable styles.
pub mod scrollable {
    use iced::widget::container;
    use iced::widget::scrollable::{AutoScroll, Rail, Scroller, Status, Style};
    use iced::{Border, Color, Shadow, border};

    use super::Theme;

    /// Thin rounded thumbs (`--scrollbar-thumb-bg`) on a transparent track.
    pub fn default(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let rail = |thumb: Color| Rail {
            background: Some(colors.scrollbar_track_bg.into()),
            border: Border::default(),
            scroller: Scroller {
                background: thumb.into(),
                border: border::rounded(theme.tokens().radii.full),
            },
        };
        let thumb = |highlighted: bool| {
            if highlighted {
                colors.scrollbar_thumb_bg_hover
            } else {
                colors.scrollbar_thumb_bg
            }
        };
        let (horizontal, vertical) = match status {
            Status::Active { .. } => (false, false),
            Status::Hovered {
                is_horizontal_scrollbar_hovered,
                is_vertical_scrollbar_hovered,
                ..
            } => (
                is_horizontal_scrollbar_hovered,
                is_vertical_scrollbar_hovered,
            ),
            Status::Dragged {
                is_horizontal_scrollbar_dragged,
                is_vertical_scrollbar_dragged,
                ..
            } => (
                is_horizontal_scrollbar_dragged,
                is_vertical_scrollbar_dragged,
            ),
        };
        Style {
            container: container::Style::default(),
            vertical_rail: rail(thumb(vertical)),
            horizontal_rail: rail(thumb(horizontal)),
            gap: None,
            auto_scroll: AutoScroll {
                background: colors.background_tertiary.into(),
                border: border::rounded(theme.tokens().radii.full)
                    .width(1)
                    .color(colors.border_color),
                shadow: Shadow::default(),
                icon: colors.text_primary_muted,
            },
        }
    }

    /// Fluxer's standard fading list scrollbar: idle rails are transparent,
    /// while hover and drag use the very same themed style as other scrollables.
    /// Chat deliberately uses the always-visible style, as its canonical Scroller does.
    pub fn fade_idle(theme: &Theme, status: Status) -> Style {
        let idle = matches!(status, Status::Active { .. });
        let mut style = default(theme, status);
        if idle {
            for rail in [&mut style.vertical_rail, &mut style.horizontal_rail] {
                rail.background = None;
                rail.scroller.background = Color::TRANSPARENT.into();
            }
        }
        style
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn fading_list_uses_shared_scrollbar_style_when_hovered() {
            let idle = Status::Active {
                is_horizontal_scrollbar_disabled: false,
                is_vertical_scrollbar_disabled: false,
            };
            let hovered = Status::Hovered {
                is_horizontal_scrollbar_hovered: false,
                is_vertical_scrollbar_hovered: true,
                is_horizontal_scrollbar_disabled: false,
                is_vertical_scrollbar_disabled: false,
            };
            let style = fade_idle(&Theme::DARK, idle);
            assert_eq!(style.vertical_rail.background, None);
            assert_eq!(style.vertical_rail.scroller.background, Color::TRANSPARENT.into());
            assert_eq!(
                fade_idle(&Theme::DARK, hovered).vertical_rail.scroller.background,
                default(&Theme::DARK, hovered).vertical_rail.scroller.background,
            );
        }
    }
}

/// SVG styles. Icons from [`crate::theme::icons`] are monochrome and take their colour here.
pub mod svg {
    use iced::widget::svg::{Status, Style};

    use super::Theme;

    /// Draws the SVG with its own colours.
    pub fn default(_theme: &Theme, _status: Status) -> Style {
        Style { color: None }
    }

    /// An icon in the muted interactive colour, brighter when hovered.
    pub fn icon(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        Style {
            color: Some(match status {
                Status::Idle => colors.text_primary_muted,
                Status::Hovered => colors.text_primary,
            }),
        }
    }

    /// An icon in `--text-tertiary`: decorations such as the channel type glyph.
    pub fn icon_muted(theme: &Theme, _status: Status) -> Style {
        Style {
            color: Some(theme.colors().text_tertiary),
        }
    }
}

/// Float styles.
pub mod float {
    use iced::widget::float::Style;

    use super::Theme;

    /// No shadow.
    pub fn default(_theme: &Theme) -> Style {
        Style::default()
    }
}

/// Table styles (a CSV file's preview, #377).
pub mod table {
    use iced::widget::table::Style;

    use super::Theme;

    /// The cells' separators in `--background-modifier-accent`, the markdown table's borders.
    pub fn default(theme: &Theme) -> Style {
        let separator = theme.colors().background_modifier_accent.into();
        Style {
            separator_x: separator,
            separator_y: separator,
        }
    }
}

/// Divider styles.
pub mod rule {
    use iced::border;
    use iced::widget::rule::{FillMode, Style};

    use super::Theme;

    /// A hairline in `--background-modifier-accent`.
    pub fn default(theme: &Theme) -> Style {
        Style {
            color: theme.colors().background_modifier_accent,
            radius: border::Radius::default(),
            fill_mode: FillMode::Full,
            snap: true,
        }
    }
}

/// Progress bar styles.
pub mod progress_bar {
    use iced::border;
    use iced::widget::progress_bar::Style;

    use super::Theme;

    /// The original's slider track and fill in every theme
    /// ([`super::slider::original_track`], `Slider.module.css:147,161-165`; #1207).
    pub fn default(theme: &Theme) -> Style {
        Style {
            background: super::slider::original_track(theme).into(),
            bar: theme.colors().brand_primary_foreground.into(),
            border: border::rounded(theme.tokens().radii.full),
        }
    }
}

/// Checkbox styles.
pub mod checkbox {
    use iced::widget::checkbox::{Status, Style};

    use super::{Theme, outline};

    /// Brand fill when checked, outlined when not.
    pub fn default(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let radius = theme.tokens().radii.sm;
        let (is_checked, is_hovered, is_disabled) = match status {
            Status::Active { is_checked } => (is_checked, false, false),
            Status::Hovered { is_checked } => (is_checked, true, false),
            Status::Disabled { is_checked } => (is_checked, false, true),
        };
        let style = if is_checked {
            let fill = if is_hovered {
                colors.brand_secondary
            } else {
                colors.brand_primary
            };
            Style {
                background: fill.into(),
                icon_color: colors.brand_primary_fill,
                border: outline(fill, radius),
                text_color: None,
            }
        } else {
            let border = if is_hovered {
                colors.text_tertiary
            } else if super::is_light(theme) {
                super::checkbox_border_light(theme)
            } else {
                colors.text_tertiary_secondary
            };
            Style {
                background: colors.background_textarea.into(),
                icon_color: colors.brand_primary_fill,
                border: outline(border, radius),
                text_color: None,
            }
        };
        if is_disabled {
            Style {
                text_color: Some(colors.text_tertiary),
                ..style
            }
        } else {
            style
        }
    }
}

/// Toggle switch styles.
pub mod toggler {
    use iced::widget::toggler::{Status, Style};
    use iced::{Background, Color};

    use super::Theme;

    /// The original's switch in every theme (`FormSwitch.module.css:63,83,97,116`; #1207):
    /// off, a `rgb(107 114 128)` track under a white knob; on, a `--brand-primary` track
    /// under a `--brand-primary-fill` knob.
    pub fn default(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let (is_toggled, is_disabled) = match status {
            Status::Active { is_toggled } | Status::Hovered { is_toggled } => (is_toggled, false),
            Status::Disabled { is_toggled } => (is_toggled, true),
        };
        let (track, knob) = if is_toggled {
            (colors.brand_primary, colors.brand_primary_fill)
        } else {
            (super::GRAY_500, Color::WHITE)
        };
        Style {
            background: track.into(),
            background_border_width: 0.0,
            background_border_color: Color::TRANSPARENT,
            foreground: knob.into(),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: is_disabled.then_some(colors.text_tertiary),
            border_radius: None,
            padding_ratio: 0.1,
        }
    }

    /// The form `Switch` (`FormSwitch.module.css`): [`default`], at half opacity while
    /// disabled (`.switchRoot.disabled { opacity: 0.5 }`).
    pub fn form(theme: &Theme, status: Status) -> Style {
        let style = default(theme, status);
        if !matches!(status, Status::Disabled { .. }) {
            return style;
        }
        let dim = |background: Background| match background {
            Background::Color(color) => color.scale_alpha(0.5).into(),
            other => other,
        };
        Style {
            background: dim(style.background),
            background_border_color: style.background_border_color.scale_alpha(0.5),
            foreground: dim(style.foreground),
            foreground_border_color: style.foreground_border_color.scale_alpha(0.5),
            ..style
        }
    }
}

/// Radio button styles.
pub mod radio {
    use iced::widget::radio::{Status, Style};

    use super::Theme;

    /// Brand dot in an outlined circle.
    pub fn default(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let (is_selected, is_hovered) = match status {
            Status::Active { is_selected } => (is_selected, false),
            Status::Hovered { is_selected } => (is_selected, true),
        };
        let light = super::is_light(theme);
        Style {
            background: colors.background_textarea.into(),
            dot_color: colors.brand_primary,
            border_width: 1.0,
            border_color: match (is_selected, is_hovered, light) {
                (true, _, true) => super::radio_selected_border_light(theme),
                (true, _, false) => colors.brand_primary,
                (false, true, _) => colors.text_tertiary,
                (false, false, true) => super::checkbox_border_light(theme),
                (false, false, false) => colors.text_tertiary_secondary,
            },
            text_color: None,
        }
    }
}

/// Slider styles.
pub mod slider {
    use iced::widget::slider::{Handle, HandleShape, Rail, Status, Style};
    use iced::{Background, Color, border, gradient};

    use super::{Theme, mix};

    /// `.track` of the original's slider (`Slider.module.css:147`):
    /// `color-mix(in srgb, --interactive-muted 82%, --background-tertiary)`.
    #[must_use]
    pub fn original_track(theme: &Theme) -> Color {
        let colors = theme.colors();
        mix(colors.background_tertiary, colors.interactive_muted, 82.0)
    }

    /// `#111`, the dark end of the light theme's fill gradient (`Slider.module.css:184`).
    pub const LIGHT_FILL_SHADE: Color = Color::from_rgb(
        0x11 as f32 / 255.0,
        0x11 as f32 / 255.0,
        0x11 as f32 / 255.0,
    );

    /// The fill (`.barFill`). The dark themes draw the first stop of its gradient, `fill`
    /// (`Slider.module.css:161-165`). The light theme draws its own gradient, left to right
    /// from `--brand-primary-foreground` to 72 % of it with 28 % `#111`
    /// (`Slider.module.css:180-187`), so the end of the fill is darker, not paler.
    #[must_use]
    pub fn fill_background(theme: &Theme, fill: Color) -> Background {
        fill_along(theme, fill, std::f32::consts::FRAC_PI_2)
    }

    /// [`fill_background`] of a vertical slider: the light gradient runs from the bottom up
    /// (`.vertical .barFill`, `0deg`, `Slider.module.css:189-195`).
    #[must_use]
    pub fn vertical_fill_background(theme: &Theme, fill: Color) -> Background {
        fill_along(theme, fill, 0.0)
    }

    /// The fill with the light gradient at the CSS `angle` (radians: 0 up, π/2 right).
    fn fill_along(theme: &Theme, fill: Color, angle: f32) -> Background {
        if !super::is_light(theme) {
            return fill.into();
        }
        let foreground = theme.colors().brand_primary_foreground;
        gradient::Linear::new(angle)
            .add_stop(0.0, foreground)
            .add_stop(1.0, mix(foreground, LIGHT_FILL_SHADE, 28.0))
            .into()
    }

    /// [`default`] for a vertical slider ([`vertical_fill_background`]).
    pub fn vertical(theme: &Theme, status: Status) -> Style {
        let style = default(theme, status);
        Style {
            rail: Rail {
                backgrounds: (
                    vertical_fill_background(theme, theme.colors().brand_primary_foreground),
                    style.rail.backgrounds.1,
                ),
                ..style.rail
            },
            ..style
        }
    }

    /// The original's slider in every theme (`Slider.module.css:147-226`; #1207):
    /// [`original_track`], a `--brand-primary-foreground` fill (the start of its gradient) and
    /// a white handle ringed in `--background-primary` mixed with 20 % brand, 62 % on hover.
    pub fn default(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let hovered = matches!(status, Status::Hovered | Status::Dragged);
        let (fill, track, handle, ring) = (
            colors.brand_primary_foreground,
            original_track(theme),
            mix(colors.background_primary, Color::WHITE, 96.0),
            mix(
                colors.background_primary,
                colors.brand_primary,
                if hovered { 62.0 } else { 20.0 },
            ),
        );
        Style {
            rail: Rail {
                backgrounds: (fill_background(theme, fill), track.into()),
                width: 6.0,
                border: border::rounded(theme.tokens().radii.full),
            },
            handle: Handle {
                shape: HandleShape::Circle { radius: 8.0 },
                background: handle.into(),
                border_width: 1.0,
                border_color: ring,
            },
        }
    }
}

/// Dropdown (`pick_list`) styles.
pub mod pick_list {
    use iced::widget::pick_list::{Status, Style};

    use super::{Theme, outline};

    /// Looks like a text input with a caret.
    pub fn default(theme: &Theme, status: Status) -> Style {
        let colors = theme.colors();
        let radius = theme.tokens().radii.lg;
        let border = match status {
            Status::Active => colors.border_color,
            Status::Hovered => colors.border_color_hover,
            Status::Opened { .. } => colors.border_color_focus,
        };
        Style {
            text_color: colors.text_primary,
            placeholder_color: colors.text_tertiary_muted,
            handle_color: colors.text_tertiary,
            background: colors.background_textarea.into(),
            border: outline(border, radius),
        }
    }
}

/// Dropdown menu styles.
pub mod menu {
    use iced::Shadow;
    use iced::widget::overlay::menu::Style;

    use super::{Theme, outline};

    /// A popout on `--background-tertiary`.
    pub fn default(theme: &Theme) -> Style {
        let colors = theme.colors();
        Style {
            background: colors.background_tertiary.into(),
            border: outline(colors.border_color, theme.tokens().radii.lg),
            text_color: colors.text_primary_muted,
            selected_text_color: colors.text_primary,
            selected_background: colors.background_modifier_selected.into(),
            shadow: Shadow::default(),
        }
    }
}

// The original's component modules also set colours under `:global(.theme-light)` (#1209).
// Each function below is the rule of the dark themes (what the client drew before) with the
// light theme's rule as its `Light` branch; the source of both is given. Dark, Dark (legacy)
// and Coal are unchanged by them.

/// Whether `theme` is the light token set, where the `.theme-light` rules apply.
#[must_use]
pub fn is_light(theme: &Theme) -> bool {
    theme.id() == ThemeId::Light
}

/// The theme a preview shows beside `theme` to show the other look (member cosmetics' sample
/// rows): Light after any dark theme, Dark after Light.
#[must_use]
pub fn opposite(theme: &Theme) -> Theme {
    if is_light(theme) {
        Theme::DARK
    } else {
        Theme::LIGHT
    }
}

/// The client's title bar (#1500, `widgets::title_bar`): the app's darkest surface, darker
/// than the channel list under it, as Discord's bar (Charles's screenshot, 2026-11-27).
/// In the dark themes that is `--background-primary`, the window's own background here
/// (the iced theme's base) and the darkest surface; in
/// the light theme `--background-primary` is the lightest, and the darkest is
/// `--background-tertiary`. The original's own bar is `--background-secondary`, the rail's
/// and the channel list's colour (`.fluxer-native-titlebar`): a deliberate divergence.
#[must_use]
pub fn title_bar(theme: &Theme) -> Color {
    if is_light(theme) {
        theme.colors().background_tertiary
    } else {
        theme.colors().background_primary
    }
}

/// `--form-surface-background`: `--background-tertiary` (`globals.css:332`), and
/// `--background-primary` in the light theme (`globals.css:352`). The surface of menus,
/// tooltips, the message hover bar, popouts and the settings sidebar
/// (`--settings-surface-background`, `--tooltip-surface`).
#[must_use]
pub fn form_surface(theme: &Theme) -> Color {
    let colors = theme.colors();
    if is_light(theme) {
        colors.background_primary
    } else {
        colors.background_tertiary
    }
}

/// `.desktopContent`, the settings page beside its sidebar: `--background-secondary`, and
/// `--background-primary` in the light theme (`SettingsModalLayout.module.css:226-228`).
#[must_use]
pub fn settings_content(theme: &Theme) -> Color {
    let colors = theme.colors();
    if is_light(theme) {
        colors.background_primary
    } else {
        colors.background_secondary
    }
}

/// `--guilds-layout-item-bg`, a rail item's round button at rest: `--guild-list-foreground`
/// (`globals.css:249`), and 72 % of it over `--background-primary` in the light theme
/// (`globals.css:351`).
#[must_use]
pub fn guild_item(theme: &Theme) -> Color {
    let colors = theme.colors();
    if is_light(theme) {
        mix(
            colors.background_primary,
            colors.guild_list_foreground,
            72.0,
        )
    } else {
        colors.guild_list_foreground
    }
}

/// The brand colour drawn as a foreground on the app's surfaces: `--brand-primary-light`,
/// which the light theme replaces with `--brand-primary-foreground` (the pale light brand
/// does not read on a light surface). The rules: `MessageUploadProgress.module.css:111-114`,
/// `GuildMembersPage.module.css:195`, `MessageThreadChip.module.css:49`,
/// `UserProfileBadges.module.css:60`, `AddFriendView.module.css:37`, `Forum.module.css:645`,
/// `Tabs.module.css:36-39`, `MediaProgressBar.module.css:145-148`,
/// `MediaVolumeControl.module.css:118-121`, `MediaPlaybackRate.module.css:68`, and the drop
/// lines `DropIndicator.module.css:29`, `GuildsLayout.module.css:800-804`,
/// `ChannelAttachmentArea.module.css:313-316`.
#[must_use]
pub fn brand_accent(theme: &Theme) -> Color {
    let colors = theme.colors();
    if is_light(theme) {
        colors.brand_primary_foreground
    } else {
        colors.brand_primary_light
    }
}

/// `TimelineList`'s dot: `--brand-primary-light`, `--brand-primary` in the light theme
/// (`TimelineList.module.css:28,32-34`).
#[must_use]
pub fn timeline_dot(theme: &Theme) -> Color {
    let colors = theme.colors();
    if is_light(theme) {
        colors.brand_primary
    } else {
        colors.brand_primary_light
    }
}

/// The image source picker's accent (`AssetSourceModal.module.css:37-41,63-70`): the
/// card's icon and its 12 % disc, and the hovered card's border, in
/// `--brand-primary-light`, `--brand-primary` in the light theme (#1209).
#[must_use]
pub fn asset_source_accent(theme: &Theme) -> Color {
    let colors = theme.colors();
    if is_light(theme) {
        colors.brand_primary
    } else {
        colors.brand_primary_light
    }
}

/// A voice message's played bars (`.waveformBarPast`): the brand colour the client drew
/// before in the dark themes (`--brand-primary`), and `--brand-primary-foreground` in the
/// light theme (`fork:…/VoiceMessagePlayer.module.css:90-92`, #1209).
#[must_use]
pub fn voice_bar_played(theme: &Theme) -> Color {
    let colors = theme.colors();
    if is_light(theme) {
        colors.brand_primary_foreground
    } else {
        colors.brand_primary
    }
}

/// The shadow of a popout card, `0 0.5rem 1rem rgb(0 0 0 / 0.24)`, lighter in the light
/// theme, `rgb(0 0 0 / 0.14)`: `ContextMenu.module.css:32,41-43`,
/// `AddOverridePopout.module.css:9,13-15`, `SearchableListPopout.module.css:9,12-14`,
/// `MessageSearchBar.module.css:147,153-155`.
#[must_use]
pub fn popout_shadow(theme: &Theme) -> iced::Shadow {
    iced::Shadow {
        color: shadow(if is_light(theme) { 0.14 } else { 0.24 }),
        offset: iced::Vector::new(0.0, 8.0),
        blur_radius: 16.0,
    }
}

/// The disc behind a welcome section's icon: `--guild-list-foreground`, and 55 % of it over
/// `--background-primary` in the light theme (`ThreadWelcomeSection.module.css:26-28`).
#[must_use]
pub fn welcome_icon(theme: &Theme) -> Color {
    let colors = theme.colors();
    if is_light(theme) {
        mix(
            colors.background_primary,
            colors.guild_list_foreground,
            55.0,
        )
    } else {
        colors.guild_list_foreground
    }
}

/// `.guildNameWithBanner { color: white }` (`GuildHeader.module.css:141-145`): the
/// community's name over its banner, and its caret.
pub const GUILD_NAME_ON_BANNER: Color = Color::WHITE;

/// The community's name in the channel list's header. Over its banner the original writes
/// it white in every theme ([`GUILD_NAME_ON_BANNER`]); here the light theme does, where
/// `--text-primary` is dark on the picture, and the dark themes keep `--text-primary`
/// (near white there, so their goldens stay as they are).
#[must_use]
pub fn guild_name(theme: &Theme, on_banner: bool) -> Color {
    if on_banner && is_light(theme) {
        GUILD_NAME_ON_BANNER
    } else {
        theme.colors().text_primary
    }
}

/// `hsl(0, 0%, 18%)`, `--keybind-hint-default-background` of the light theme
/// (`KeybindHint.module.css:43-46`), under `--text-on-dark`.
pub const KEYBIND_HINT_LIGHT: Color = Color::from_rgb(0.18, 0.18, 0.18);

/// `.key` of a tooltip's keybind hint: background and text. `--background-secondary` under
/// `--text-secondary` (`KeybindHint.module.css:28-29`), and in the light theme
/// [`KEYBIND_HINT_LIGHT`] under `--text-on-dark` (`:43-46`).
#[must_use]
pub fn keybind_hint(theme: &Theme) -> (Color, Color) {
    let colors = theme.colors();
    if is_light(theme) {
        (KEYBIND_HINT_LIGHT, colors.text_on_dark)
    } else {
        (colors.background_secondary, colors.text_secondary)
    }
}

/// Tailwind's `gray-300`, `rgb(209 213 219)`: an embed card's loading skeleton in the light
/// theme (`EmbedCard.module.css:185-187`); [`GRAY_600`] in the others (`:180-183`).
pub const GRAY_300: Color = Color::from_rgb8(209, 213, 219);

/// An embed card's loading skeleton (`EmbedCard.module.css:180-187`).
#[must_use]
pub fn embed_skeleton(theme: &Theme) -> Color {
    if is_light(theme) { GRAY_300 } else { GRAY_600 }
}

/// The channel list's rows (`ChannelItem.module.css`), with the light theme's block
/// (`:392-429`).
pub mod channel_item {
    use iced::Color;

    use super::{Theme, is_light};

    /// A category's name and caret: `--text-tertiary-muted` (`.channelItemCategory`,
    /// `.categoryIcon`, `:202,327`), `--text-primary` in the light theme (`:393-395,422-424`).
    #[must_use]
    pub fn category(theme: &Theme) -> Color {
        let colors = theme.colors();
        if is_light(theme) {
            colors.text_primary
        } else {
            colors.text_tertiary_muted
        }
    }

    /// A category's "+" at rest: `--text-tertiary-muted` (`.createChannelButton`, `:353`),
    /// `--text-primary` in the light theme (`:426-428`); `--text-primary` hovered in all.
    #[must_use]
    pub fn create_button(theme: &Theme, hovered: bool) -> Color {
        let colors = theme.colors();
        if hovered || is_light(theme) {
            colors.text_primary
        } else {
            colors.text_tertiary_muted
        }
    }

    /// A channel's icon at rest, neither selected nor unread: `--text-tertiary-muted`
    /// (`.channelItemIconUnselected`, `:122-124`), `--text-tertiary` in the light theme
    /// (`:414-416`).
    #[must_use]
    pub fn icon_at_rest(theme: &Theme) -> Color {
        let colors = theme.colors();
        if is_light(theme) {
            colors.text_tertiary
        } else {
            colors.text_tertiary_muted
        }
    }
}

/// The light theme's unchecked checkbox and radio border, `color-mix(in srgb,
/// var(--text-secondary) 70%, #000 30%)` (`Checkbox.module.css:37-39`,
/// `RadioGroup.module.css:16-17`), where the dark themes draw a paler ring.
#[must_use]
pub fn checkbox_border_light(theme: &Theme) -> Color {
    mix(theme.colors().text_secondary, Color::BLACK, 30.0)
}

/// The light theme's chosen radio's ring, `color-mix(in srgb, var(--brand-primary-foreground)
/// 85%, var(--text-primary) 15%)` (`RadioGroup.module.css:18`).
#[must_use]
pub fn radio_selected_border_light(theme: &Theme) -> Color {
    let colors = theme.colors();
    mix(colors.brand_primary_foreground, colors.text_primary, 15.0)
}

/// The upload overlay's active status indicator (`.statusIndicatorActive` and its
/// `.statusIcon`): fill and border `--brand-primary-light` under a
/// `--brand-primary-light-fill` icon (`UploadDropModal.module.css:104-115`), and
/// `--brand-primary` under `--brand-primary-fill` in the light theme (`:118-125`). Returns
/// (fill and border, icon).
#[must_use]
pub fn upload_status_active(theme: &Theme) -> (Color, Color) {
    let colors = theme.colors();
    if is_light(theme) {
        (colors.brand_primary, colors.brand_primary_fill)
    } else {
        (colors.brand_primary_light, colors.brand_primary_light_fill)
    }
}

/// A `RadioGroup` option's ring: `dark`, what the dark themes draw, and in the light theme
/// [`radio_selected_border_light`] when `chosen`, else [`checkbox_border_light`]
/// (`RadioGroup.module.css:16-21`).
#[must_use]
pub fn radio_ring(theme: &Theme, chosen: bool, dark: Color) -> Color {
    match (is_light(theme), chosen) {
        (true, true) => radio_selected_border_light(theme),
        (true, false) => checkbox_border_light(theme),
        (false, _) => dark,
    }
}

/// `--action-toolbar-shadow`, `0 0.375rem 0.875rem rgb(0 0 0 / 0.18)`, and in the light theme
/// `--action-toolbar-shadow-light`, the same at 0.1 (`ActionToolbar.module.css:9-10,29-31`):
/// an upload's action bar.
#[must_use]
pub fn action_toolbar_shadow(theme: &Theme) -> iced::Shadow {
    iced::Shadow {
        color: shadow(if is_light(theme) { 0.1 } else { 0.18 }),
        offset: iced::Vector::new(0.0, 6.0),
        blur_radius: 14.0,
    }
}

/// A placeholder row's circle and name bar: `--background-modifier-accent` at the skeleton's
/// opacity, 0.45 (`Skeleton.module.css:4-18`; [`crate::widgets::skeleton::OPACITY`]).
#[must_use]
pub fn skeleton(theme: &Theme) -> Color {
    theme
        .colors()
        .background_modifier_accent
        .scale_alpha(crate::widgets::skeleton::OPACITY)
}

/// A placeholder row's status bar: `--background-modifier-accent` at the muted skeleton's
/// opacity, 0.35 (`.emphasisMuted`, `Skeleton.module.css:55`;
/// [`crate::widgets::skeleton::OPACITY_MUTED`]).
#[must_use]
pub fn skeleton_muted(theme: &Theme) -> Color {
    theme
        .colors()
        .background_modifier_accent
        .scale_alpha(crate::widgets::skeleton::OPACITY_MUTED)
}
