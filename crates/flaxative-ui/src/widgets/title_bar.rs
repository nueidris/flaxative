//! The client's own title bar and window edges (#1500), drawn in place of the system's
//! decorations: Discord's bar on Windows, as Charles asked (his screenshot of it, 2026-11-27),
//! and the original desktop app's
//! (`fork:fluxer_app/src/features/app/components/layout/{NativeTitlebar,NativeWindowControls}.tsx`,
//! `app/globals.css` `.fluxer-native-titlebar*`) in its metrics.
//!
//! ```text
//! +--------------------------------------------------------------------------------------------+
//! | ← → Flaxative 2026.1127.532      (W) wickedsun          [⇩] [inbox] |  —  |  □  |  ✕  |
//! +--------------------------------------------------------------------------------------------+
//! | (the client, [`crate::view_client`])                                                        |
//! ```
//!
//! - [`view`] draws the bar: [`HEIGHT`] tall (the original's `--native-titlebar-height: 32px`),
//!   in [`palette::title_bar`], darker than the channel list under it as Discord's.
//!   - Left: the back and forward arrows ([`HistoryArrow`]: the channel history Alt+←/Alt+→
//!     walk, `flaxative_core::keynav::history_available`), dimmed and inert where it leads
//!     nowhere; then the build's name as the window title has it
//!     ([`crate::app::product_title`]: `Flaxative 2026.1127.532`, `Flaxative Preview …`),
//!     muted, with the `--debug-info` version line for its tooltip.
//!   - Centre, centred in the window: where the window is ([`Place`]): a community's icon and
//!     name, a DM's picture and name, or the home glyph and "Direct Messages".
//!   - Right: the update button while there is one
//!     ([`update_button`](crate::screens::main::update_button)'s states and click), the inbox
//!     button (the header's), a 1 px separator in `--border-color`, then the window buttons
//!     in Windows' order and proportions ([`BUTTON_WIDTH`] × [`HEIGHT`]): minimise, maximise
//!     (restore while maximised), close, which turns the danger colour under the pointer.
//!   - Narrow windows ([`fit`]): the version goes first, then the centre's name shrinks with
//!     an ellipsis, then the centre goes; the buttons stay.
//! - [`Gesture`] turns the bar's pointer events into what the window does: a press that moves
//!   [`CLICK_SLOP`] starts the system's move ([`Action::Drag`], `window::drag`; on Wayland the
//!   compositor then takes the pointer), two presses within [`DOUBLE_CLICK`] and
//!   [`CLICK_SLOP`] maximise or restore, a right press opens the system's window menu where
//!   the platform has one. A press alone starts nothing, so the second press of a double
//!   click reaches the bar. Everything between the left part and the right part is the drag
//!   area, the centre title included; the buttons are not.
//! - [`resize_band`] lays an invisible band of [`RESIZE_EDGE`] over the window's edges and
//!   [`RESIZE_CORNER`] at its corners ([`resize_edge`]), which shows the resize pointer and
//!   starts the system's resize (`window::drag_resize`): an undecorated window has none
//!   otherwise. Not while maximised or fullscreen ([`Chrome::edges`]).
//! - [`chrome`] puts the three together around the client, as [`Chrome`] says; while the bar
//!   is drawn ([`bar_drawn`]) the channel header leaves out the update and inbox buttons the
//!   bar holds. In the normal floating state of a window opened transparent the window's
//!   four outer corners are rounded ([`Chrome::rounded`],
//!   [`window_corners`](crate::widgets::window_corners)).
//!
//! The buttons are not in the keyboard focus order (iced's buttons take no focus, and the
//! original's are `tabIndex={-1}`); Alt+F4, Super+arrows and Alt+Space stay the system's.
//! No help button: the client has no help destination (Ctrl+Shift+H, "Open help", opens
//! Settings → Keybinds).

use std::rc::Rc;
use std::time::{Duration, Instant};

use flaxative_core::selectors::UpdateButtonModel;
use flaxative_core::theme_css::Part;
use fluxer_proto::Snowflake;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{self, Widget};
use iced::advanced::{Clipboard, Shell, renderer};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{
    button, column, container, mouse_area, responsive, row, space, stack, svg, text,
};
use iced::window::Direction;
use iced::{Background, Center, Color, Element as IcedElement, Fill, Font, Length, Padding, Point};
use iced::{Rectangle, Size, mouse};

use crate::Element;
use crate::screens::main::header::{INBOX_KEYS, INBOX_LABEL};
use crate::screens::main::status_popout::ellipsize_in;
use crate::screens::main::update_button::{self, Spin};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette, skin};
use crate::widgets::inline_flow::measure_text;
use crate::widgets::tooltip::{shown_keys, tooltip_for, tooltip_with_keybind};
use crate::widgets::window_corners;

/// The bar's height at zoom 100 % (`--native-titlebar-height: 32px`; it follows the zoom, as
/// the rest of the window).
pub const HEIGHT: f32 = 32.0;
/// A window button's width: Windows' 46 px caption buttons, at the bar's [`HEIGHT`].
pub const BUTTON_WIDTH: f32 = 46.0;
/// The window buttons' glyphs (`.fluxer-native-titlebar__control svg`: 17 px).
pub const GLYPH_SIZE: f32 = 16.0;
/// The action buttons (arrows, update, inbox: `.fluxer-native-titlebar__action`): 32 px
/// square, `border-radius: 8px`, an 18 px glyph; the arrows' glyph a little smaller.
pub const ACTION_SIZE: f32 = 32.0;
pub const ACTION_RADIUS: f32 = 8.0;
pub const ACTION_GLYPH: f32 = 18.0;
pub const ARROW_GLYPH: f32 = 16.0;
/// Between two action buttons.
pub const ACTION_GAP: f32 = 4.0;
/// The bar's gap (`.fluxer-native-titlebar { gap: 8px }`) and its left padding.
pub const GAP: f32 = 8.0;
pub const EDGE_PADDING: f32 = 8.0;
/// The product and version: 12 px, medium, muted.
pub const VERSION_SIZE: f32 = 12.0;
const VERSION_FONT: Font = FONT_SANS_MEDIUM;
/// `.left { opacity: 0.8 }`: the version is `--text-primary-muted` at 80 %.
const WORDMARK_OPACITY: f32 = 0.8;
/// The centre: an 18 px icon, 8 px, the name at 14 px semibold.
pub const PLACE_ICON: f32 = 18.0;
pub const PLACE_GAP: f32 = 8.0;
pub const PLACE_NAME_SIZE: f32 = 14.0;
const PLACE_FONT: Font = FONT_SANS_SEMIBOLD;
/// The centre keeps this far from both sides' parts, and shows only with room for this much
/// of its name.
pub const CENTRE_MARGIN: f32 = 16.0;
pub const MIN_NAME: f32 = 40.0;
/// The separator before the window buttons: 1 px, 20 px high, 8 px on either side.
pub const SEPARATOR_WIDTH: f32 = 1.0;
pub const SEPARATOR_HEIGHT: f32 = 20.0;
pub const SEPARATOR_MARGIN: f32 = 8.0;
/// A dimmed arrow (nowhere to go).
const DISABLED_OPACITY: f32 = 0.35;
/// The invisible resize band along each edge, and how far a corner reaches along its edges.
pub const RESIZE_EDGE: f32 = 6.0;
pub const RESIZE_CORNER: f32 = 10.0;
/// Two presses this close in time and place are a double click (the usual platform values:
/// Windows' 500 ms default is long, desktops on Linux use 400 ms), and a press must move this
/// far before it becomes a move of the window (Windows' `SM_CXDRAG`).
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);
pub const CLICK_SLOP: f32 = 4.0;

/// `MINIMIZE_WINDOW_DESCRIPTOR` (`NativeWindowControls.tsx:14-17`): the button's tooltip.
pub const MINIMIZE: &str = "Minimize window";
/// `MAXIMIZE_WINDOW_DESCRIPTOR` (`:22-25`).
pub const MAXIMIZE: &str = "Maximize window";
/// `RESTORE_WINDOW_DESCRIPTOR` (`:18-21`): the maximise button while maximised.
pub const RESTORE: &str = "Restore window";
/// `CLOSE_WINDOW_DESCRIPTOR` (`:26-29`).
pub const CLOSE: &str = "Close window";
/// The arrows' tooltips: the labels of the keybinds they share
/// ([`crate::keybinds::table`], `InputKeybind.ts` `navigate_history_back/forward`).
pub const BACK: &str = "Move back through viewed channel history";
pub const FORWARD: &str = "Move forward through viewed channel history";
pub const BACK_KEYS: &[&str] = &["Alt", "\u{2190}"];
pub const FORWARD_KEYS: &[&str] = &["Alt", "\u{2192}"];

thread_local! {
    static TILING_DESKTOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the desktop is a tiling window manager, as the shell read it at start
/// (`flaxative_core::shell::title_bar::tiling_desktop`): what "Use the system title bar" shows
/// while the user has not chosen. `false` until set.
#[must_use]
pub fn tiling_desktop() -> bool {
    TILING_DESKTOP.get()
}

/// Makes `tiling` the [`tiling_desktop`] of this thread. The shell calls it at start; tests
/// call it in place of a desktop.
pub fn set_tiling_desktop(tiling: bool) {
    TILING_DESKTOP.set(tiling);
}

/// How the window is dressed: whose title bar it has and how it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chrome {
    /// "Use the system title bar" as it applies to the window
    /// (`flaxative_core::shell::title_bar::uses_system_title_bar`).
    pub system_title_bar: bool,
    pub maximized: bool,
    /// The call view's or a video's fullscreen (`app::window_fullscreen`).
    pub fullscreen: bool,
    /// Whether the window was opened with a transparent surface, so its corners can be cut
    /// (`app::dressed`): under the client's bar, on a desktop that composites, not on
    /// Windows (whose DWM rounds the window itself), not with `FLUXER_SQUARE_WINDOW`.
    pub transparent: bool,
    /// The app zoom in percent (`app::scale_factor`): the corners' radius is window chrome
    /// and does not follow it.
    pub zoom: u16,
}

impl Chrome {
    /// Whether the client draws its bar: not over the system's, not in fullscreen (as the
    /// system's is hidden there).
    #[must_use]
    pub fn bar(self) -> bool {
        !self.system_title_bar && !self.fullscreen
    }

    /// Whether the client's resize band lies over the edges: only where it draws the bar (the
    /// system's decorations bring their own edges) and the window can be resized (not
    /// maximised).
    #[must_use]
    pub fn edges(self) -> bool {
        self.bar() && !self.maximized
    }

    /// Whether the window's four outer corners are rounded
    /// ([`window_corners::CORNER_RADIUS`]): in the window's normal floating state under the
    /// client's bar, on a window opened transparent. Square (as before) when maximised, in
    /// fullscreen, under the system's title bar (which draws its own frame), on a window
    /// opened opaque. A window tiled to a screen edge stays rounded: neither winit 0.30 nor
    /// iced 0.14 reports the tiled state.
    #[must_use]
    pub fn rounded(self) -> bool {
        self.transparent && self.edges()
    }

    /// The corners' radius in the view's logical pixels: [`window_corners::CORNER_RADIUS`] at
    /// the monitor's scale, whatever the app zoom.
    #[must_use]
    pub fn corner_radius(self) -> f32 {
        let zoom = if self.zoom == 0 { 100 } else { self.zoom };
        window_corners::CORNER_RADIUS * 100.0 / f32::from(zoom)
    }
}

/// What the bar asks of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Message {
    Minimize,
    /// Maximise, or restore while maximised (the middle button).
    ToggleMaximize,
    /// The close button: the same as the system's close request.
    Close,
    /// The pointer moved over the bar's empty part, to this point in it.
    Moved(Point),
    Pressed,
    Released,
    /// A right press on the bar: the system's window menu.
    RightPressed,
    /// A press on the resize band, at that edge.
    Resize(Edge),
    /// The back arrow: Alt+←.
    Back,
    /// The forward arrow: Alt+→.
    Forward,
    /// The update button: the header's click (`UpdateAction::ButtonClicked`).
    Update,
    /// The inbox button: the header's (`main::Message::ToggleInbox`).
    Inbox,
}

/// What a gesture on the bar does to the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Start the system's move (`window::drag`).
    Drag,
    /// Maximise or restore (`window::toggle_maximize`).
    ToggleMaximize,
    /// The system's window menu (`window::show_system_menu`).
    ShowMenu,
}

/// The bar's pointer: where it is, where the left button went down (until it is released or
/// the press became a move) and the last press, for a double click.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gesture {
    pointer: Option<Point>,
    down: Option<Point>,
    last_press: Option<(Point, Instant)>,
}

impl Gesture {
    /// What `message` (one of the bar's pointer messages) does at `now`.
    pub fn update(&mut self, message: Message, now: Instant) -> Option<Action> {
        match message {
            Message::Moved(point) => self.moved(point),
            Message::Pressed => self.pressed(now),
            Message::Released => {
                self.down = None;
                None
            }
            Message::RightPressed => {
                self.down = None;
                Some(Action::ShowMenu)
            }
            _ => None,
        }
    }

    fn moved(&mut self, point: Point) -> Option<Action> {
        self.pointer = Some(point);
        let down = self.down?;
        if down.distance(point) < CLICK_SLOP {
            return None;
        }
        // The system has the pointer from here (and on Wayland the release never comes):
        // the press is done, and it is no first click of a double click.
        self.down = None;
        self.last_press = None;
        Some(Action::Drag)
    }

    fn pressed(&mut self, now: Instant) -> Option<Action> {
        let point = self.pointer?;
        let double = self.last_press.is_some_and(|(at, when)| {
            now.saturating_duration_since(when) <= DOUBLE_CLICK && at.distance(point) < CLICK_SLOP
        });
        if double {
            // The second press neither moves the window nor starts another double click.
            self.down = None;
            self.last_press = None;
            return Some(Action::ToggleMaximize);
        }
        self.down = Some(point);
        self.last_press = Some((point, now));
        None
    }
}

/// An edge or corner of the window, where the resize band starts a resize.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    North,
    South,
    East,
    West,
    NorthEast,
    NorthWest,
    SouthEast,
    SouthWest,
}

impl Edge {
    /// The direction `window::drag_resize` takes.
    #[must_use]
    pub fn direction(self) -> Direction {
        match self {
            Self::North => Direction::North,
            Self::South => Direction::South,
            Self::East => Direction::East,
            Self::West => Direction::West,
            Self::NorthEast => Direction::NorthEast,
            Self::NorthWest => Direction::NorthWest,
            Self::SouthEast => Direction::SouthEast,
            Self::SouthWest => Direction::SouthWest,
        }
    }

    /// The pointer shown over it.
    #[must_use]
    pub fn interaction(self) -> mouse::Interaction {
        match self {
            Self::North | Self::South => mouse::Interaction::ResizingVertically,
            Self::East | Self::West => mouse::Interaction::ResizingHorizontally,
            Self::NorthWest | Self::SouthEast => mouse::Interaction::ResizingDiagonallyDown,
            Self::NorthEast | Self::SouthWest => mouse::Interaction::ResizingDiagonallyUp,
        }
    }
}

/// The edge of a window of `size` that `point` (in the window) is on: within
/// [`RESIZE_EDGE`] of an edge, a corner when also within [`RESIZE_CORNER`] of the edge across;
/// `None` elsewhere, and everywhere while `chrome` has no band ([`Chrome::edges`]).
#[must_use]
pub fn resize_edge(point: Point, size: Size, chrome: Chrome) -> Option<Edge> {
    if !chrome.edges() || point.x < 0.0 || point.y < 0.0 {
        return None;
    }
    let (x, y) = (point.x, point.y);
    if x >= size.width || y >= size.height {
        return None;
    }
    let (left, right) = (x < RESIZE_EDGE, x >= size.width - RESIZE_EDGE);
    let (top, bottom) = (y < RESIZE_EDGE, y >= size.height - RESIZE_EDGE);
    let (near_left, near_right) = (x < RESIZE_CORNER, x >= size.width - RESIZE_CORNER);
    let (near_top, near_bottom) = (y < RESIZE_CORNER, y >= size.height - RESIZE_CORNER);
    Some(if (top && near_left) || (left && near_top) {
        Edge::NorthWest
    } else if (top && near_right) || (right && near_top) {
        Edge::NorthEast
    } else if (bottom && near_left) || (left && near_bottom) {
        Edge::SouthWest
    } else if (bottom && near_right) || (right && near_bottom) {
        Edge::SouthEast
    } else if top {
        Edge::North
    } else if bottom {
        Edge::South
    } else if left {
        Edge::West
    } else if right {
        Edge::East
    } else {
        return None;
    })
}

/// The window buttons, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Minimize,
    /// Maximise, or restore while maximised.
    Maximize,
    Close,
}

impl Button {
    pub const ALL: [Self; 3] = [Self::Minimize, Self::Maximize, Self::Close];

    /// What a press does.
    #[must_use]
    pub fn message(self) -> Message {
        match self {
            Self::Minimize => Message::Minimize,
            Self::Maximize => Message::ToggleMaximize,
            Self::Close => Message::Close,
        }
    }

    /// Its glyph (the original's Phosphor icons, bold) and tooltip, with the window
    /// `maximized` or not.
    #[must_use]
    pub fn glyph(self, maximized: bool) -> (IconName, &'static str) {
        match (self, maximized) {
            (Self::Minimize, _) => (IconName::MinusBold, MINIMIZE),
            (Self::Maximize, false) => (IconName::SquareBold, MAXIMIZE),
            (Self::Maximize, true) => (IconName::CopySimpleBold, RESTORE),
            (Self::Close, _) => (IconName::X, CLOSE),
        }
    }
}

/// Where the window is, as the bar's centre shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The community's or the person's name, or "Direct Messages".
    pub name: String,
    pub kind: PlaceKind,
}

/// What kind of place [`Place`] is, which picks its small icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    /// A community: its icon, or its initials as the rail draws them.
    Community(Snowflake),
    /// A DM, a group DM or personal notes: the picture its header shows.
    Dm(Snowflake),
    /// The friends page or the DMs without one open: the rail's home glyph.
    Home,
}

/// The inbox button in the bar: whether its popout is open, and whether its tooltip shows the
/// shortcut ("Keyboard hints").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inbox {
    pub open: bool,
    pub hints: bool,
}

/// What the bar shows besides the window buttons (#1500, Discord's bar on Windows): see the
/// module's documentation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BarModel {
    /// The back and forward arrows, whether each leads anywhere
    /// (`flaxative_core::keynav::history_available`); `None`: no arrows (logged out).
    pub history: Option<(bool, bool)>,
    /// Whether "Keyboard hints" shows the arrows' and the inbox's shortcuts.
    pub hints: bool,
    /// The build, as the window title names it ([`crate::app::product_title`]):
    /// `Flaxative 2026.1127.532`, `Flaxative Preview 2026.1127.532`, `Flaxative dev 5817ae6c`.
    pub product: String,
    /// The version line `--debug-info` starts with, the product's tooltip; empty: none.
    pub version_line: String,
    /// The centre: where the window is.
    pub place: Option<Place>,
    /// The update button, while there is one, and where its spinner is.
    pub update: Option<(UpdateButtonModel, Spin)>,
    /// The inbox button; `None` while logged out.
    pub inbox: Option<Inbox>,
}

/// Draws the small icon of [`BarModel::place`]: the shell knows the store and the images.
pub type PlaceIcon<'a> = Rc<dyn Fn() -> Element<'a, Message> + 'a>;

/// What the bar draws: its model, and the centre's icon.
#[derive(Clone)]
pub struct Bar<'a> {
    pub model: BarModel,
    pub icon: Option<PlaceIcon<'a>>,
}

impl Bar<'_> {
    /// The bar with `model` and no centre icon.
    #[must_use]
    pub fn plain(model: BarModel) -> Self {
        Self { model, icon: None }
    }
}

impl std::fmt::Debug for Bar<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bar")
            .field("model", &self.model)
            .field("icon", &self.icon.is_some())
            .finish()
    }
}

/// How the bar's parts fit a window `width` wide ([`fit`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// Whether the product and version show at the left.
    pub version: bool,
    /// The room for the centre's name, or `None`: no centre.
    pub name: Option<f32>,
    /// The left part's width (the edge, the arrows, the version).
    pub left: f32,
    /// The right part's width (the update and inbox buttons, the separator, the window
    /// buttons).
    pub right: f32,
}

/// The widths [`fit`] places: the arrows' (0 without), the product's text, the right part's,
/// and the centre's name text (`None`: no centre).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Widths {
    pub arrows: f32,
    pub version: f32,
    pub right: f32,
    pub name: Option<f32>,
}

/// How the bar fits `width` (#1500, narrow windows): the centre is centred in the window and
/// keeps [`CENTRE_MARGIN`] from both sides' parts, so its room is the window less twice the
/// wider side. The version gives way first (the centre's name does not fit beside it), then
/// the name shrinks, cut with an ellipsis, down to [`MIN_NAME`], then the centre goes. The
/// buttons always stay.
#[must_use]
pub fn fit(width: f32, widths: Widths) -> Fit {
    let base = EDGE_PADDING + widths.arrows;
    let with_version = base + widths.version + GAP;
    let room = |left: f32| width - 2.0 * (left.max(widths.right) + CENTRE_MARGIN);
    let centre = |room: f32| room - PLACE_ICON - PLACE_GAP;
    let version_alone = widths.version > 0.0 && with_version + GAP + widths.right <= width;
    let Some(name) = widths.name else {
        return Fit {
            version: version_alone,
            name: None,
            left: if version_alone { with_version } else { base },
            right: widths.right,
        };
    };
    if version_alone && centre(room(with_version)) >= name {
        return Fit {
            version: true,
            name: Some(name),
            left: with_version,
            right: widths.right,
        };
    }
    let room = centre(room(base));
    Fit {
        version: false,
        name: (room >= MIN_NAME.min(name)).then(|| room.min(name)),
        left: base,
        right: widths.right,
    }
}

/// The right part's width with `actions` buttons (update, inbox) before the separator.
#[must_use]
pub fn right_width(actions: usize) -> f32 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "two buttons at most, and three window buttons"
    )]
    let (actions, windows) = (actions as f32, Button::ALL.len() as f32);
    let actions = if actions > 0.0 {
        actions * ACTION_SIZE + (actions - 1.0) * ACTION_GAP + SEPARATOR_MARGIN
    } else {
        0.0
    };
    actions + SEPARATOR_WIDTH + SEPARATOR_MARGIN + windows * BUTTON_WIDTH
}

/// How far the inbox button's right edge is from the window's: its popout opens under it,
/// right-aligned with it (#1500).
#[must_use]
pub fn inbox_right() -> f32 {
    right_width(0) + SEPARATOR_MARGIN
}

/// Draws the bar, with the window `maximized` or not.
pub fn view<'a>(bar: Bar<'a>, maximized: bool) -> Element<'a, Message> {
    let bar = Rc::new(bar);
    let laid = responsive(move |size| laid_out(&bar, maximized, size.width));
    container(laid)
        .width(Fill)
        .height(HEIGHT)
        .style(skin::surface(Part::TitleBar, |theme: &Theme| {
            container::Style {
                background: Some(palette::title_bar(theme).into()),
                ..container::Style::default()
            }
        }))
        .into()
}

/// The bar laid out for a window `width` wide ([`fit`]).
fn laid_out<'a>(bar: &Bar<'a>, maximized: bool, width: f32) -> Element<'a, Message> {
    let model = &bar.model;
    let actions = usize::from(model.update.is_some()) + usize::from(model.inbox.is_some());
    let name_width = model
        .place
        .as_ref()
        .map(|place| measure_text(&place.name, PLACE_FONT, PLACE_NAME_SIZE).ceil());
    let fit = fit(
        width,
        Widths {
            arrows: if model.history.is_some() {
                2.0 * ACTION_SIZE + ACTION_GAP + GAP
            } else {
                0.0
            },
            version: measure_text(&model.product, VERSION_FONT, VERSION_SIZE).ceil(),
            right: right_width(actions),
            name: name_width,
        },
    );

    // The left: the arrows, the product and version.
    let mut left = row![].align_y(Center).spacing(ACTION_GAP);
    if let Some((back, forward)) = model.history {
        let hints = model.hints;
        left = left
            .push(history_button(HistoryArrow::Back, back, hints))
            .push(history_button(HistoryArrow::Forward, forward, hints));
    }
    let left = container(left.push(fit.version.then(|| version(model))).spacing(GAP))
        .padding(Padding {
            left: EDGE_PADDING,
            ..Padding::ZERO
        })
        .width(fit.left)
        .height(Fill)
        .align_y(Center)
        .clip(true);

    // The middle, the drag area: the centre title, placed in the window's middle.
    let side = fit.left.max(fit.right) + CENTRE_MARGIN;
    let centre = fit.name.zip(model.place.as_ref()).map(|(room, place)| {
        let name = ellipsize_in(&place.name, room, PLACE_NAME_SIZE, PLACE_FONT);
        let icon: Element<'a, Message> = bar
            .icon
            .as_ref()
            .map_or_else(|| space().width(PLACE_ICON).into(), |icon| icon());
        row![
            container(icon)
                .width(PLACE_ICON)
                .height(PLACE_ICON)
                .clip(true),
            text(name)
                .size(PLACE_NAME_SIZE)
                .font(PLACE_FONT)
                .wrapping(Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary),
                })
        ]
        .spacing(PLACE_GAP)
        .align_y(Center)
    });
    let handle = mouse_area(
        container(centre)
            .padding(Padding {
                left: (side - fit.left).max(0.0),
                right: (side - fit.right).max(0.0),
                ..Padding::ZERO
            })
            .center_x(Fill)
            .center_y(Fill)
            .clip(true),
    )
    .on_move(Message::Moved)
    .on_press(Message::Pressed)
    .on_release(Message::Released)
    .on_right_press(Message::RightPressed);

    // The right: update, inbox, the separator, the window buttons.
    let mut right = row![].align_y(Center).spacing(ACTION_GAP);
    if let Some((update, spin)) = &model.update {
        right = right.push(update_action(update, *spin));
    }
    if let Some(inbox) = model.inbox {
        right = right.push(inbox_action(inbox));
    }
    let separator = container(space())
        .width(SEPARATOR_WIDTH)
        .height(SEPARATOR_HEIGHT)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().border_color.into()),
            ..container::Style::default()
        });
    let windows = Button::ALL.into_iter().fold(row![], |buttons, which| {
        buttons.push(window_button(which, maximized))
    });
    let right = row![
        right,
        container(separator).padding(Padding {
            left: if actions > 0 { SEPARATOR_MARGIN } else { 0.0 },
            right: SEPARATOR_MARGIN,
            ..Padding::ZERO
        }),
        windows
    ]
    .align_y(Center)
    .width(fit.right)
    .height(Fill);

    row![left, handle, right].height(Fill).into()
}

/// The product and version at the left, muted (the original's wordmark: `.left
/// { color: --text-primary-muted; opacity: 0.8 }`), with the `--debug-info` version line for
/// its tooltip.
fn version<'a>(model: &BarModel) -> Element<'a, Message> {
    let label = text(model.product.clone())
        .size(VERSION_SIZE)
        .font(VERSION_FONT)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(
                theme
                    .colors()
                    .text_primary_muted
                    .scale_alpha(WORDMARK_OPACITY),
            ),
        });
    if model.version_line.is_empty() {
        label.into()
    } else {
        tooltip_for(label, &model.version_line, Position::Bottom).into()
    }
}

/// The back and forward arrows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryArrow {
    Back,
    Forward,
}

impl HistoryArrow {
    /// Its glyph, tooltip (the keybind's label, `InputKeybind.ts`), shortcut and message.
    #[must_use]
    pub fn parts(self) -> (IconName, &'static str, &'static [&'static str], Message) {
        match self {
            Self::Back => (IconName::ArrowLeft, BACK, BACK_KEYS, Message::Back),
            Self::Forward => (
                IconName::ArrowRightBold,
                FORWARD,
                FORWARD_KEYS,
                Message::Forward,
            ),
        }
    }
}

/// An arrow: dimmed and inert where the history leads nowhere.
fn history_button<'a>(arrow: HistoryArrow, enabled: bool, hints: bool) -> Element<'a, Message> {
    let (icon, label, keys, message) = arrow.parts();
    // The renderer tints a glyph with its colour's channels only: the dimming is an opacity.
    let glyph = svg(icons::svg(icon))
        .width(ARROW_GLYPH)
        .height(ARROW_GLYPH)
        .opacity(if enabled { 1.0 } else { DISABLED_OPACITY })
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(action_color(
                theme,
                enabled,
                status == svg::Status::Hovered,
                false,
            )),
        });
    let pressable = action_button(glyph.into(), false).on_press_maybe(enabled.then_some(message));
    tooltip_with_keybind(pressable, label, shown_keys(keys, hints), Position::Bottom).into()
}

/// The update button in the bar: its glyph and tooltip as in the header
/// ([`update_button`](crate::screens::main::update_button)), the bar's size.
fn update_action<'a>(model: &UpdateButtonModel, spin: Spin) -> Element<'a, Message> {
    let glyph = update_button::glyph(model, false, spin, ACTION_GLYPH);
    let pressable =
        action_button(glyph, false).on_press_maybe(model.enabled.then_some(Message::Update));
    tooltip_for(pressable, &model.tooltip, Position::Bottom).into()
}

/// The inbox button in the bar: as the header's (`UtilityButtons.tsx` `InboxButton`).
fn inbox_action<'a>(inbox: Inbox) -> Element<'a, Message> {
    let open = inbox.open;
    let glyph = svg(icons::svg(IconName::Inbox))
        .width(ACTION_GLYPH)
        .height(ACTION_GLYPH)
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(action_color(
                theme,
                true,
                status == svg::Status::Hovered,
                open,
            )),
        });
    let pressable = action_button(glyph.into(), open).on_press(Message::Inbox);
    tooltip_with_keybind(
        pressable,
        INBOX_LABEL,
        shown_keys(INBOX_KEYS, inbox.hints),
        Position::Bottom,
    )
    .into()
}

/// An action button of the bar (`.fluxer-native-titlebar__action`): [`ACTION_SIZE`] square,
/// rounded, transparent; `--background-modifier-hover` under the pointer,
/// `--background-modifier-selected` pressed or while `on`.
fn action_button<'a>(glyph: Element<'a, Message>, on: bool) -> button::Button<'a, Message, Theme> {
    button(container(glyph).center(Fill))
        .width(ACTION_SIZE)
        .height(ACTION_SIZE)
        .padding(0)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let background = match status {
                button::Status::Hovered => Some(colors.background_modifier_hover),
                button::Status::Pressed => Some(colors.background_modifier_selected),
                _ if on => Some(colors.background_modifier_selected),
                _ => None,
            };
            button::Style {
                background: background.map(Background::Color),
                border: iced::border::rounded(ACTION_RADIUS),
                ..button::Style::default()
            }
        })
}

/// An action's glyph: `--text-secondary` at rest, `--text-primary` hovered or `on`; one that
/// leads nowhere stays `--text-secondary` (dimmed by its opacity).
fn action_color(theme: &Theme, enabled: bool, hovered: bool, on: bool) -> Color {
    let colors = theme.colors();
    if !enabled {
        colors.text_secondary
    } else if hovered || on {
        colors.text_primary
    } else {
        colors.text_secondary
    }
}

/// One window button, its glyph centred, its tooltip under it.
fn window_button<'a>(which: Button, maximized: bool) -> Element<'a, Message> {
    let (icon, label) = which.glyph(maximized);
    let close = which == Button::Close;
    let glyph = svg(icons::svg(icon))
        .width(GLYPH_SIZE)
        .height(GLYPH_SIZE)
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(glyph_color(theme, close, status == svg::Status::Hovered)),
        });
    let pressable = button(container(glyph).center_x(Fill).center_y(Fill))
        .width(BUTTON_WIDTH)
        .height(Fill)
        .padding(0)
        .on_press(which.message())
        .style(move |theme: &Theme, status| button_style(theme, close, status));
    tooltip_for(pressable, label, Position::Bottom).into()
}

/// The glyph: `--text-secondary` at rest, `--text-primary` under the pointer, white on the
/// close button's danger colour (`.controlButton`, `.closeButton:hover`).
fn glyph_color(theme: &Theme, close: bool, hovered: bool) -> Color {
    let colors = theme.colors();
    match (close, hovered) {
        (true, true) => colors.button_danger_text,
        (false, true) => colors.text_primary,
        (_, false) => colors.text_secondary,
    }
}

/// The button's surface: none at rest; a light one under the pointer
/// (`--background-modifier-hover`) and pressed (`--background-modifier-selected`); the close
/// button the danger colour (`--button-danger-fill`, `--button-danger-active-fill` pressed).
fn button_style(theme: &Theme, close: bool, status: button::Status) -> button::Style {
    let colors = theme.colors();
    let background = match (close, status) {
        (true, button::Status::Hovered) => Some(colors.button_danger_fill),
        (true, button::Status::Pressed) => Some(colors.button_danger_active_fill),
        (false, button::Status::Hovered) => Some(colors.background_modifier_hover),
        (false, button::Status::Pressed) => Some(colors.background_modifier_selected),
        _ => None,
    };
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: background.map(Background::Color),
        text_color: glyph_color(theme, close, hovered),
        ..button::Style::default()
    }
}

/// `content` dressed as `chrome` says: under the bar ([`view`]) when the client draws it, with
/// the resize band over the edges ([`resize_band`]) when the window can be resized from them.
/// `bar` is what the bar shows; `map` maps the bar's messages into the window's.
pub fn chrome<'a, M: Clone + 'a>(
    content: Element<'a, M>,
    chrome: Chrome,
    bar: Bar<'a>,
    map: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    if !chrome.bar() {
        return content;
    }
    let map = Rc::new(map);
    let on_bar = Rc::clone(&map);
    let window: Element<'a, M> =
        column![view(bar, chrome.maximized).map(move |m| on_bar(m)), content]
            .width(Fill)
            .height(Fill)
            .into();
    if !chrome.edges() {
        return window;
    }
    let window: Element<'a, M> = stack![window, resize_band(chrome).map(move |m| map(m))]
        .width(Fill)
        .height(Fill)
        .into();
    if chrome.rounded() {
        window_corners::rounded(window, chrome.corner_radius())
    } else {
        window
    }
}

thread_local! {
    static BAR_DRAWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the window being drawn has the client's bar, which then holds the update and
/// inbox buttons: the channel header leaves them out ([`set_bar_drawn`]). `false` until
/// set: the system's title bar, the header as it always was (the screenshot suite's
/// default).
#[must_use]
pub fn bar_drawn() -> bool {
    BAR_DRAWN.get()
}

/// Makes `drawn` the [`bar_drawn`] of this thread: the shell sets it before it draws the
/// window, as [`Chrome::bar`] says; tests set it for the header under the bar.
pub fn set_bar_drawn(drawn: bool) {
    BAR_DRAWN.set(drawn);
}

/// The invisible band over the window's edges ([`resize_edge`]): the resize pointer over it, a
/// left press on it is [`Message::Resize`]; everything else passes through to what is under
/// it.
pub fn resize_band<'a>(chrome: Chrome) -> Element<'a, Message> {
    IcedElement::new(ResizeBand { chrome })
}

struct ResizeBand {
    chrome: Chrome,
}

impl ResizeBand {
    fn edge(&self, layout: Layout<'_>, cursor: mouse::Cursor) -> Option<Edge> {
        let bounds = layout.bounds();
        let point = cursor.position_in(bounds)?;
        resize_edge(point, bounds.size(), self.chrome)
    }
}

impl Widget<Message, Theme, iced::Renderer> for ResizeBand {
    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut widget::Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        _tree: &mut widget::Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if let iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
            && let Some(edge) = self.edge(layout, cursor)
        {
            shell.publish(Message::Resize(edge));
            shell.capture_event();
        }
    }

    fn draw(
        &self,
        _tree: &widget::Tree,
        _renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
    }

    fn mouse_interaction(
        &self,
        _tree: &widget::Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.edge(layout, cursor)
            .map_or(mouse::Interaction::None, Edge::interaction)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL: Chrome = Chrome {
        system_title_bar: false,
        maximized: false,
        fullscreen: false,
        transparent: true,
        zoom: 100,
    };

    #[test]
    fn the_corners_are_rounded_only_floating_under_the_clients_bar_on_a_transparent_window() {
        assert!(NORMAL.rounded(), "floating, the client's bar, transparent");
        let square = [
            Chrome {
                maximized: true,
                ..NORMAL
            },
            Chrome {
                fullscreen: true,
                ..NORMAL
            },
            Chrome {
                system_title_bar: true,
                ..NORMAL
            },
            // Opened opaque: the system's bar at start, Windows, `FLUXER_SQUARE_WINDOW`, an
            // X11 display without a compositing manager.
            Chrome {
                transparent: false,
                ..NORMAL
            },
            Chrome {
                system_title_bar: true,
                maximized: true,
                ..NORMAL
            },
        ];
        for chrome in square {
            assert!(!chrome.rounded(), "{chrome:?}");
        }
    }

    #[test]
    fn the_corner_radius_follows_the_monitor_not_the_zoom() {
        assert!((NORMAL.corner_radius() - window_corners::CORNER_RADIUS).abs() < f32::EPSILON);
        // At 125 % zoom the view's logical pixels are 1.25 times larger: 8 of them make the
        // same 10 px at the monitor's scale.
        let zoomed = Chrome {
            zoom: 125,
            ..NORMAL
        };
        assert!((zoomed.corner_radius() * 1.25 - window_corners::CORNER_RADIUS).abs() < 1e-4);
        let unset = Chrome { zoom: 0, ..NORMAL };
        assert!((unset.corner_radius() - window_corners::CORNER_RADIUS).abs() < f32::EPSILON);
    }

    #[test]
    fn the_bar_and_its_edges_follow_the_window() {
        assert!(NORMAL.bar() && NORMAL.edges());
        let maximized = Chrome {
            maximized: true,
            ..NORMAL
        };
        assert!(maximized.bar(), "a maximised window keeps the bar");
        assert!(!maximized.edges(), "but cannot be resized from its edges");
        let fullscreen = Chrome {
            fullscreen: true,
            ..NORMAL
        };
        assert!(!fullscreen.bar() && !fullscreen.edges());
        let system = Chrome {
            system_title_bar: true,
            ..NORMAL
        };
        assert!(
            !system.bar() && !system.edges(),
            "the system's decorations instead"
        );
        let system_maximized = Chrome {
            maximized: true,
            ..system
        };
        assert!(!system_maximized.bar() && !system_maximized.edges());
    }

    const WIDTHS: Widths = Widths {
        arrows: 2.0 * ACTION_SIZE + ACTION_GAP + GAP,
        version: 150.0,
        right: 2.0 * ACTION_SIZE + ACTION_GAP + 2.0 * SEPARATOR_MARGIN + 1.0 + 138.0,
        name: Some(100.0),
    };

    #[test]
    fn wide_windows_fit_everything() {
        let fit = fit(1280.0, WIDTHS);
        assert!(fit.version);
        assert_eq!(fit.name, Some(100.0));
        assert_eq!(fit.left, EDGE_PADDING + WIDTHS.arrows + 150.0 + GAP);
        assert_eq!(fit.right, WIDTHS.right);
    }

    #[test]
    fn the_version_goes_first_then_the_name_shrinks_then_goes() {
        // Where the whole name no longer fits beside the version: the version goes, the name
        // stays whole.
        let left = EDGE_PADDING + WIDTHS.arrows + 150.0 + GAP;
        let side = left.max(WIDTHS.right) + CENTRE_MARGIN;
        let needed = 2.0 * side + PLACE_ICON + PLACE_GAP + 100.0;
        let just = fit(needed, WIDTHS);
        assert!(just.version && just.name == Some(100.0));
        let less = fit(needed - 1.0, WIDTHS);
        assert!(!less.version, "{less:?}");
        assert_eq!(less.name, Some(100.0));
        // Narrower: the name shrinks.
        let side = (EDGE_PADDING + WIDTHS.arrows).max(WIDTHS.right) + CENTRE_MARGIN;
        let shrunk = fit(2.0 * side + PLACE_ICON + PLACE_GAP + 60.0, WIDTHS);
        assert_eq!(shrunk.name, Some(60.0));
        // Then it goes.
        let gone = fit(2.0 * side + PLACE_ICON + PLACE_GAP + MIN_NAME - 1.0, WIDTHS);
        assert_eq!(gone.name, None);
        assert!(!gone.version);
        // At the window's minimum width: nothing but the arrows and the buttons.
        let narrow = fit(480.0, WIDTHS);
        assert!(!narrow.version && narrow.name.is_none());
        assert!(narrow.left + narrow.right <= 480.0);
    }

    #[test]
    fn without_a_centre_the_version_stays_while_it_fits() {
        let alone = Widths {
            name: None,
            ..WIDTHS
        };
        assert!(fit(640.0, alone).version);
        assert!(
            !fit(
                EDGE_PADDING + alone.arrows + 150.0 + GAP + alone.right,
                alone
            )
            .version
        );
        let short = Widths {
            name: Some(20.0),
            ..WIDTHS
        };
        // A short name shows whole even under the minimum room.
        let side = (EDGE_PADDING + WIDTHS.arrows).max(WIDTHS.right) + CENTRE_MARGIN;
        assert_eq!(
            fit(2.0 * side + PLACE_ICON + PLACE_GAP + 20.0, short).name,
            Some(20.0)
        );
    }

    #[test]
    fn the_right_part_and_the_inbox_place() {
        assert_eq!(right_width(0), 1.0 + SEPARATOR_MARGIN + 3.0 * BUTTON_WIDTH);
        assert_eq!(
            right_width(2),
            2.0 * ACTION_SIZE + ACTION_GAP + 2.0 * SEPARATOR_MARGIN + 1.0 + 3.0 * BUTTON_WIDTH
        );
        assert_eq!(
            inbox_right(),
            2.0 * SEPARATOR_MARGIN + 1.0 + 3.0 * BUTTON_WIDTH
        );
    }

    #[test]
    fn the_arrows_parts() {
        assert_eq!(
            HistoryArrow::Back.parts(),
            (IconName::ArrowLeft, BACK, BACK_KEYS, Message::Back)
        );
        assert_eq!(
            HistoryArrow::Forward.parts(),
            (
                IconName::ArrowRightBold,
                FORWARD,
                FORWARD_KEYS,
                Message::Forward
            )
        );
        // The keybinds' own labels.
        let labels: Vec<&str> = crate::keybinds::table()
            .iter()
            .map(|bind| bind.label)
            .collect();
        assert!(labels.contains(&BACK) && labels.contains(&FORWARD));
    }

    #[test]
    fn buttons_in_windows_order_with_their_messages_and_glyphs() {
        assert_eq!(
            Button::ALL.map(Button::message),
            [Message::Minimize, Message::ToggleMaximize, Message::Close]
        );
        assert_eq!(
            Button::ALL.map(|button| button.glyph(false)),
            [
                (IconName::MinusBold, MINIMIZE),
                (IconName::SquareBold, MAXIMIZE),
                (IconName::X, CLOSE),
            ]
        );
        // Maximised, the middle button restores.
        assert_eq!(
            Button::Maximize.glyph(true),
            (IconName::CopySimpleBold, RESTORE)
        );
        assert_eq!(Button::Minimize.glyph(true), Button::Minimize.glyph(false));
        assert_eq!(Button::Close.glyph(true), Button::Close.glyph(false));
        // The original's labels (American spelling, as every string of the client).
        assert_eq!(
            [MINIMIZE, MAXIMIZE, RESTORE, CLOSE],
            [
                "Minimize window",
                "Maximize window",
                "Restore window",
                "Close window"
            ]
        );
    }

    #[test]
    fn a_press_alone_does_not_move_the_window() {
        let now = Instant::now();
        let mut gesture = Gesture::default();
        assert_eq!(
            gesture.update(Message::Moved(Point::new(50.0, 10.0)), now),
            None
        );
        assert_eq!(gesture.update(Message::Pressed, now), None);
        // Within the slop: still a click.
        assert_eq!(
            gesture.update(Message::Moved(Point::new(52.0, 11.0)), now),
            None
        );
        assert_eq!(gesture.update(Message::Released, now), None);
        // Released: moving is hovering.
        assert_eq!(
            gesture.update(Message::Moved(Point::new(90.0, 10.0)), now),
            None
        );
    }

    #[test]
    fn a_press_that_moves_starts_the_systems_move_once() {
        let now = Instant::now();
        let mut gesture = Gesture::default();
        gesture.update(Message::Moved(Point::new(50.0, 10.0)), now);
        gesture.update(Message::Pressed, now);
        assert_eq!(
            gesture.update(Message::Moved(Point::new(50.0 + CLICK_SLOP, 10.0)), now),
            Some(Action::Drag)
        );
        // The system has the pointer now (no release comes on Wayland): once only.
        assert_eq!(
            gesture.update(Message::Moved(Point::new(80.0, 10.0)), now),
            None
        );
        // A move is no first click: a press right after it is a new first press.
        let later = now + Duration::from_millis(100);
        assert_eq!(gesture.update(Message::Pressed, later), None);
    }

    #[test]
    fn two_presses_close_in_time_and_place_maximise() {
        let start = Instant::now();
        let mut gesture = Gesture::default();
        gesture.update(Message::Moved(Point::new(50.0, 10.0)), start);
        assert_eq!(gesture.update(Message::Pressed, start), None);
        gesture.update(Message::Released, start);
        gesture.update(Message::Moved(Point::new(51.0, 11.0)), start);
        let second = start + DOUBLE_CLICK;
        assert_eq!(
            gesture.update(Message::Pressed, second),
            Some(Action::ToggleMaximize)
        );
        // The second press starts no move, however far the pointer then goes, and no third
        // press makes another double click with it.
        assert_eq!(
            gesture.update(Message::Moved(Point::new(90.0, 12.0)), second),
            None
        );
        gesture.update(Message::Released, second);
        gesture.update(Message::Moved(Point::new(90.0, 12.0)), second);
        let third = second + Duration::from_millis(100);
        assert_eq!(gesture.update(Message::Pressed, third), None);
        assert_eq!(
            gesture.update(Message::Pressed, third + Duration::from_millis(100)),
            Some(Action::ToggleMaximize)
        );
    }

    #[test]
    fn slow_or_distant_presses_are_two_clicks() {
        let start = Instant::now();
        // Too slow.
        let mut gesture = Gesture::default();
        gesture.update(Message::Moved(Point::new(50.0, 10.0)), start);
        gesture.update(Message::Pressed, start);
        gesture.update(Message::Released, start);
        let late = start + DOUBLE_CLICK + Duration::from_millis(1);
        assert_eq!(gesture.update(Message::Pressed, late), None);
        // Too far (the pointer moved while up, so no move started).
        let mut gesture = Gesture::default();
        gesture.update(Message::Moved(Point::new(50.0, 10.0)), start);
        gesture.update(Message::Pressed, start);
        gesture.update(Message::Released, start);
        gesture.update(Message::Moved(Point::new(50.0 + CLICK_SLOP, 10.0)), start);
        assert_eq!(gesture.update(Message::Pressed, start), None);
        // Before the pointer was ever seen, a press is nothing.
        assert_eq!(Gesture::default().update(Message::Pressed, start), None);
    }

    #[test]
    fn a_right_press_opens_the_window_menu() {
        let now = Instant::now();
        let mut gesture = Gesture::default();
        gesture.update(Message::Moved(Point::new(50.0, 10.0)), now);
        gesture.update(Message::Pressed, now);
        assert_eq!(
            gesture.update(Message::RightPressed, now),
            Some(Action::ShowMenu)
        );
        // It ended the left press: no move follows.
        assert_eq!(
            gesture.update(Message::Moved(Point::new(90.0, 10.0)), now),
            None
        );
    }

    #[test]
    fn resize_band_hit_zones() {
        let size = Size::new(800.0, 600.0);
        let at = |x, y| resize_edge(Point::new(x, y), size, NORMAL);
        // Corners, on either edge within the corner's reach.
        assert_eq!(at(0.0, 0.0), Some(Edge::NorthWest));
        assert_eq!(at(9.0, 2.0), Some(Edge::NorthWest));
        assert_eq!(at(2.0, 9.0), Some(Edge::NorthWest));
        assert_eq!(at(799.0, 0.0), Some(Edge::NorthEast));
        assert_eq!(at(791.0, 5.0), Some(Edge::NorthEast));
        assert_eq!(at(0.0, 599.0), Some(Edge::SouthWest));
        assert_eq!(at(799.0, 599.0), Some(Edge::SouthEast));
        assert_eq!(at(795.0, 591.0), Some(Edge::SouthEast));
        // Edges.
        assert_eq!(at(400.0, 0.0), Some(Edge::North));
        assert_eq!(at(400.0, 5.9), Some(Edge::North));
        assert_eq!(at(400.0, 594.0), Some(Edge::South));
        assert_eq!(at(0.0, 300.0), Some(Edge::West));
        assert_eq!(at(794.0, 300.0), Some(Edge::East));
        assert_eq!(at(10.0, 3.0), Some(Edge::North), "past the corner's reach");
        // Inside, and outside the window.
        assert_eq!(at(400.0, 6.0), None);
        assert_eq!(at(6.0, 300.0), None);
        assert_eq!(at(400.0, 300.0), None);
        assert_eq!(at(-1.0, 300.0), None);
        assert_eq!(at(800.0, 300.0), None);
        // No band while maximised, fullscreen or under the system's decorations.
        for chrome in [
            Chrome {
                maximized: true,
                ..NORMAL
            },
            Chrome {
                fullscreen: true,
                ..NORMAL
            },
            Chrome {
                system_title_bar: true,
                ..NORMAL
            },
        ] {
            assert_eq!(resize_edge(Point::new(0.0, 0.0), size, chrome), None);
            assert_eq!(resize_edge(Point::new(400.0, 0.0), size, chrome), None);
        }
    }

    #[test]
    fn edges_show_their_resize_pointer() {
        use mouse::Interaction::{
            ResizingDiagonallyDown, ResizingDiagonallyUp, ResizingHorizontally, ResizingVertically,
        };
        assert_eq!(Edge::North.interaction(), ResizingVertically);
        assert_eq!(Edge::South.interaction(), ResizingVertically);
        assert_eq!(Edge::East.interaction(), ResizingHorizontally);
        assert_eq!(Edge::West.interaction(), ResizingHorizontally);
        assert_eq!(Edge::NorthWest.interaction(), ResizingDiagonallyDown);
        assert_eq!(Edge::SouthEast.interaction(), ResizingDiagonallyDown);
        assert_eq!(Edge::NorthEast.interaction(), ResizingDiagonallyUp);
        assert_eq!(Edge::SouthWest.interaction(), ResizingDiagonallyUp);
        assert!(matches!(Edge::NorthWest.direction(), Direction::NorthWest));
        assert!(matches!(Edge::South.direction(), Direction::South));
    }
}
