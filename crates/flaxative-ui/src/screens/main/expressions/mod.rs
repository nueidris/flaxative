//! The expression picker (Text chat spec §3.4, §9.5; the fork's
//! `feat/expressions/components/popouts/ExpressionPickerPopout.{tsx,module.css}`): a popout
//! above the composer's buttons, 592 × 690 by default, resizable from its edges (width
//! snapping to the 48 px emoji track, size kept on this machine, #414), with the tabs "GIFs",
//! "Media", "Stickers" and "Emojis" in its header.
//!
//! - [`emoji_grid`]: the emoji picker (`channel/components/EmojiPicker.tsx`): search, the
//!   virtualised grid of 48 px cells, the category rail with guild icons, the inspector
//!   footer, the [`skin_tone`] selector and the premium banner.
//! - [`stickers`]: the sticker picker (`StickersPicker.tsx`), 120 px tracks, 4 per row at
//!   the default size.
//! - [`memes`]: the saved media (`pickers/memes/*`), a masonry of the user's saved files.
//! - [`gifs`]: the GIF picker (`pickers/gif/*`): the default view's tiles, trending,
//!   favourites, categories and search in a masonry of animated previews.
//!
//! It opens from the composer's GIFs / Media / Stickers / Emojis buttons (each toggles its
//! tab, `useTextareaExpressionPicker.tsx`), from Ctrl+E, Ctrl+G and Ctrl+S, and (Text chat 29) from
//! the hover bar's "Add Reaction" with [`Message::Open`] and a reaction target, which shows
//! the emoji tab only (`EmojiPickerPopout.tsx`). A pick with Shift held keeps it open.
//!
//! The custom status modal (Daily use 32) opens it in its pick-one mode
//! ([`State::open_pick_one`], `visibleTabs={['emojis']}` with `onEmojiSelect`): the emoji tab
//! alone, every emoji the user may use anywhere, and the emoji picked goes back to the modal
//! ([`State::take_picked`]) instead of the store; the picker closes on it.
//!
//! What the user picks becomes `UserAction::{PickEmoji, PickSticker, PickMeme, PickGif}`; the store
//! decides what a pick does (insert, react, send, pending sticker). Everything else here is
//! view state ([`State`], in `Local::expressions`).

pub mod emoji_grid;
pub mod gifs;
pub mod memes;
pub mod skin_tone;
pub mod stickers;

use flaxative_core::chat::GifView;
use flaxative_core::chat::PickTarget;
use flaxative_core::selectors::{EmojiPickerModel, PickerFilter, emoji_picker, gif_picker};
use flaxative_core::settings::{LocalChange, Popout, SettingsAction};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, UserAction};
use fluxer_proto::Snowflake;
use iced::keyboard::Modifiers;
use iced::widget::{
    Row, Space, button, column, container, mouse_area, opaque, responsive, row, space, stack, text,
};
use iced::{Fill, Padding, Pixels, Point, Rectangle, Size, mouse};
use url::Url;

use super::composer::InputButton;
use super::media;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::skin::surface;
use crate::widgets::glass::OnGlass as _;

/// `EXPRESSION_PICKER_DEFAULT_SIZE`.
pub const DEFAULT_SIZE: Size = Size::new(592.0, 690.0);
/// `EXPRESSION_PICKER_MIN_SIZE`.
pub const MIN_SIZE: Size = Size::new(360.0, 360.0);
/// `EXPRESSION_PICKER_CATEGORY_RAIL_WIDTH` (`.categoryList { width: 2.875rem }`).
pub const RAIL_WIDTH: f32 = 46.0;
/// `.container { border: 0.0625rem }`.
pub const BORDER: f32 = 1.0;
/// `EMOJI_GRID_SCROLLER_PADDING_WIDTH`: the list's padding left and right.
pub const LIST_PADDING_X: f32 = 8.0;
/// `.list { padding: var(--spacing-3) … 0 }`: above the first row.
pub const LIST_PADDING_TOP: f32 = 12.0;
/// `EXPRESSION_PICKER_GRID_CHROME_WIDTH`: rail, both borders, both list paddings.
pub const GRID_CHROME: f32 = RAIL_WIDTH + 2.0 * BORDER + 2.0 * LIST_PADDING_X;
/// `EXPRESSION_PICKER_WIDTH_SNAP.step` (`EMOJI_GRID_TRACK_WIDTH`).
pub const WIDTH_STEP: f32 = 48.0;
/// `EXPRESSION_PICKER_VIEWPORT_PADDING`.
pub const VIEWPORT_PADDING: f32 = 16.0;
/// `.inspector { height: 3rem }`.
pub const INSPECTOR_HEIGHT: f32 = 48.0;
/// `.header` padding (`--spacing-3`) and the gap between the tabs and the search bar.
const HEADER_PADDING: f32 = 12.0;
/// `.tab`: 4 px × 8 px padding around a 20 px line.
const TAB_HEIGHT: f32 = 28.0;
/// `.searchInput { min-height: 2.25rem }`.
pub const SEARCH_HEIGHT: f32 = 36.0;
/// The popout's distance above its button (`PopoverPopouts.tsx` `offsetMainAxis`).
const OFFSET: f32 = 8.0;
/// `offsetCrossAxis: 16` of `useTextareaExpressionPicker.tsx`: its right edge is this far
/// right of the button's.
const CROSS_OFFSET: f32 = 16.0;
/// Where the popout sits when no button placed it (Ctrl+E before any click): this far above
/// the window's bottom, about the composer's height.
const FALLBACK_BOTTOM: f32 = 80.0;
/// The resize handles' thickness.
const HANDLE: f32 = 6.0;
/// `DEFAULT_PREMIUM_PRODUCT_NAME` (`app/config/ProductConstants.ts`).
pub const PREMIUM_PRODUCT_NAME: &str = "Plutonium";

/// A tab of the picker, in the original's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    Gifs,
    Media,
    Stickers,
    /// `ExpressionPicker.selectedTab` starts here.
    #[default]
    Emojis,
}

impl Tab {
    pub const ALL: [Self; 4] = [Self::Gifs, Self::Media, Self::Stickers, Self::Emojis];

    /// `GIFS_DESCRIPTOR`, `MEDIA_DESCRIPTOR`, `STICKERS_DESCRIPTOR`, `EMOJIS_DESCRIPTOR`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Gifs => "GIFs",
            Self::Media => "Media",
            Self::Stickers => "Stickers",
            Self::Emojis => "Emojis",
        }
    }

    /// The tab a composer button opens; `None` for Send.
    #[must_use]
    pub const fn from_button(button: InputButton) -> Option<Self> {
        match button {
            InputButton::Gifs => Some(Self::Gifs),
            InputButton::Media => Some(Self::Media),
            InputButton::Stickers => Some(Self::Stickers),
            InputButton::Emojis => Some(Self::Emojis),
            InputButton::Send => None,
        }
    }

    #[must_use]
    pub const fn button(self) -> InputButton {
        match self {
            Self::Gifs => InputButton::Gifs,
            Self::Media => InputButton::Media,
            Self::Stickers => InputButton::Stickers,
            Self::Emojis => InputButton::Emojis,
        }
    }
}

/// The tabs shown for `target`: emoji only for a reaction; the GIFs tab only when the
/// instance has a GIF provider (`RuntimeConfig.gifEnabled`).
#[must_use]
pub fn tabs(app: &App, target: &PickTarget) -> Vec<Tab> {
    match target {
        PickTarget::Reaction { .. }
        | PickTarget::PollAnswer { .. }
        | PickTarget::PollQuestion { .. } => vec![Tab::Emojis],
        PickTarget::Composer { .. } => Tab::ALL
            .into_iter()
            .filter(|tab| *tab != Tab::Gifs || app.session.gif.is_some())
            .collect(),
    }
}

/// The tabs `open` offers: [`tabs`] for its target, the emoji tab alone in the pick-one
/// mode.
fn offered(app: &App, open: &Open) -> Vec<Tab> {
    if open.pick_one {
        vec![Tab::Emojis]
    } else {
        tabs(app, &open.target)
    }
}

/// `clampResizablePaneDimension` with the width snap: within `[360, max]`, then down to
/// `64 + n × 48`, or one step up when that falls under the minimum.
#[must_use]
pub fn snap_width(requested: f32, max: f32) -> f32 {
    let max = max.floor().max(1.0);
    let min = MIN_SIZE.width.min(max);
    let requested = if requested.is_finite() {
        requested.round()
    } else {
        min
    };
    let bounded = requested.min(max).max(min);
    let fitted = GRID_CHROME + ((bounded - GRID_CHROME) / WIDTH_STEP).floor() * WIDTH_STEP;
    if fitted >= min {
        return fitted;
    }
    let raised = fitted + WIDTH_STEP;
    if raised <= max {
        raised
    } else if fitted > 0.0 {
        fitted
    } else {
        bounded
    }
}

/// `requested` inside the window less [`VIEWPORT_PADDING`] on each side, at least
/// [`MIN_SIZE`], the width snapped ([`snap_width`]).
#[must_use]
pub fn clamp_size(requested: Size, window: Size) -> Size {
    let max_width = window.width - 2.0 * VIEWPORT_PADDING;
    let max_height = (window.height - 2.0 * VIEWPORT_PADDING).floor().max(1.0);
    let min_height = MIN_SIZE.height.min(max_height);
    let height = if requested.height.is_finite() {
        requested.height.round()
    } else {
        min_height
    };
    Size::new(
        snap_width(requested.width, max_width),
        height.min(max_height).max(min_height),
    )
}

/// Where the popout's top left goes: its bottom [`OFFSET`] above `anchor` and its right
/// edge [`CROSS_OFFSET`] right of the anchor's (`top-end`), kept inside the window.
#[must_use]
pub fn place(anchor: Option<Rectangle>, size: Size, window: Size) -> Point {
    let (right, bottom) = match anchor {
        Some(anchor) => (anchor.x + anchor.width + CROSS_OFFSET, anchor.y - OFFSET),
        None => (
            window.width - VIEWPORT_PADDING,
            window.height - FALLBACK_BOTTOM,
        ),
    };
    let x = (right - size.width)
        .min(window.width - VIEWPORT_PADDING - size.width)
        .max(VIEWPORT_PADDING);
    let y = (bottom - size.height)
        .min(window.height - VIEWPORT_PADDING - size.height)
        .max(VIEWPORT_PADDING);
    Point::new(x, y)
}

/// What the picker is open for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Open {
    /// The channel the expressions are used in.
    pub channel_id: Snowflake,
    pub target: PickTarget,
    /// The button that opened it, in window coordinates.
    pub anchor: Option<Rectangle>,
    /// Picks one emoji for the custom status modal: `target` and `channel_id` are not used.
    pub pick_one: bool,
}

/// An edge or corner the popout is resized from. It grows up and left, away from its
/// button, so those are the edges that move.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    Top,
    Left,
    TopLeft,
}

/// A resize in progress.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Resize {
    edge: Edge,
    /// The size when the drag started.
    from: Size,
    /// The pointer at the first move.
    origin: Option<Point>,
}

/// The picker's view state.
#[derive(Clone, Debug)]
pub struct State {
    /// `None` while closed.
    pub open: Option<Open>,
    /// The tab shown (kept while closed, as `ExpressionPicker.selectedTab`).
    pub tab: Tab,
    /// The popout's size, as the user left it (`UI_EXPRESSION_PICKER_SIZE`): the stored one
    /// (`[chat] expression_picker_width`, `_height`) once the picker was opened, #414.
    pub size: Size,
    /// The stored size was taken in ([`State::adopt_stored_size`]).
    size_adopted: bool,
    /// The composer's expression buttons the picker was opened from, in window coordinates:
    /// a click on one switches the tab (or closes the picker on its own tab) instead of
    /// closing it as a click outside does (`onCloseRequest` of
    /// `useTextareaExpressionPicker.tsx`, #414).
    pub buttons: Vec<(Tab, Rectangle)>,
    pub emoji: emoji_grid::State,
    pub stickers: stickers::State,
    pub memes: memes::State,
    pub gifs: gifs::State,
    /// The skin tone choices are unfolded.
    pub skin_tones_open: bool,
    /// The premium banner was dismissed.
    pub banner_dismissed: bool,
    /// Shift is held: a pick keeps the picker open.
    shift: bool,
    resize: Option<Resize>,
    /// A scroll the grid of the tab is to make, for the shell to carry out.
    scroll: Option<(Tab, f32)>,
    /// The search field is to take the keyboard focus.
    focus: bool,
    /// The GIFs tab was just shown: the store is to start its default view
    /// ([`State::take_gifs_shown`]).
    gifs_shown: bool,
    /// The emoji picked in the pick-one mode, for the custom status modal.
    picked: Option<flaxative_core::chat::EmojiRef>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: None,
            tab: Tab::default(),
            size: DEFAULT_SIZE,
            size_adopted: false,
            buttons: Vec::new(),
            emoji: emoji_grid::State::default(),
            stickers: stickers::State::default(),
            memes: memes::State::default(),
            gifs: gifs::State::default(),
            skin_tones_open: false,
            banner_dismissed: false,
            shift: false,
            resize: None,
            scroll: None,
            focus: false,
            gifs_shown: false,
            picked: None,
        }
    }
}

/// The scrollable of each tab's grid.
#[must_use]
pub fn grid_id(tab: Tab) -> iced::widget::Id {
    iced::widget::Id::new(match tab {
        Tab::Gifs => "expression-picker-gifs",
        Tab::Media => "expression-picker-media",
        Tab::Stickers => "expression-picker-stickers",
        Tab::Emojis => "expression-picker-emojis",
    })
}

/// The search field of the picker.
pub const SEARCH_ID: &str = "expression-picker-search";

impl State {
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// A composer button (or its shortcut) for `tab` in `channel_id`: opens the picker on
    /// it, switches to it, or closes the picker when it already shows it
    /// (`handleExpressionPickerTabToggle`).
    pub fn toggle(&mut self, channel_id: Snowflake, tab: Tab, anchor: Option<Rectangle>) {
        match &mut self.open {
            Some(open)
                if open.target == (PickTarget::Composer { channel_id }) && !open.pick_one =>
            {
                if self.tab == tab {
                    self.close();
                } else {
                    self.tab = tab;
                    if anchor.is_some() {
                        open.anchor = anchor;
                    }
                    self.focus = true;
                    self.gifs_shown = tab == Tab::Gifs;
                }
            }
            _ => {
                self.tab = tab;
                self.open_for(Open {
                    channel_id,
                    target: PickTarget::Composer { channel_id },
                    anchor,
                    pick_one: false,
                });
            }
        }
    }

    /// A composer's expression button (its bounds `anchor`) for `tab`: [`toggle`], and the
    /// composer's expression buttons are remembered, so that a click on another one
    /// switches the tab while the picker is open (#414). The stored size is taken in.
    ///
    /// [`toggle`]: Self::toggle
    pub fn toggle_from_composer(
        &mut self,
        channel_id: Snowflake,
        tab: Tab,
        anchor: Rectangle,
        app: &App,
    ) {
        self.toggle(channel_id, tab, Some(anchor));
        self.adopt_stored_size(app);
        self.buttons = if self.is_open() {
            composer_buttons(app, tab, anchor)
        } else {
            Vec::new()
        };
    }

    /// Takes in the size stored for this machine, once (`UI_EXPRESSION_PICKER_SIZE`, #414);
    /// a resize writes it back ([`Message::ResizeEnd`]).
    pub fn adopt_stored_size(&mut self, app: &App) {
        if self.size_adopted {
            return;
        }
        if let Some((width, height)) = stored_size(app) {
            self.size = Size::new(f32::from(width), f32::from(height));
            self.size_adopted = true;
        }
    }

    fn open_for(&mut self, open: Open) {
        self.buttons = Vec::new();
        self.open = Some(open);
        self.skin_tones_open = false;
        self.resize = None;
        self.emoji = emoji_grid::State::default();
        self.stickers = stickers::State::default();
        self.memes = memes::State::default();
        self.gifs = gifs::State::default();
        self.focus = true;
        self.gifs_shown = matches!(open.target, PickTarget::Composer { .. })
            && !open.pick_one
            && self.tab == Tab::Gifs;
    }

    /// Opens the emoji tab beside `anchor` to pick one emoji for the custom status modal.
    pub fn open_pick_one(&mut self, anchor: Rectangle, app: &App) {
        self.picked = None;
        self.adopt_stored_size(app);
        let channel_id = app.ui.selected_channel.unwrap_or(Snowflake(0));
        self.open_for(Open {
            channel_id,
            target: PickTarget::Composer { channel_id },
            anchor: Some(anchor),
            pick_one: true,
        });
    }

    /// The picker is open in its pick-one mode.
    #[must_use]
    pub fn pick_one(&self) -> bool {
        self.open.is_some_and(|open| open.pick_one)
    }

    /// The emoji picked in the pick-one mode, once.
    pub fn take_picked(&mut self) -> Option<flaxative_core::chat::EmojiRef> {
        self.picked.take()
    }

    /// The tabs the open picker offers ([`tabs`]; the emoji tab alone in the pick-one
    /// mode); none while closed.
    #[must_use]
    pub fn offered(&self, app: &App) -> Vec<Tab> {
        self.open
            .map(|open| offered(app, &open))
            .unwrap_or_default()
    }

    /// Closes the picker; `true` if it was open (Escape, a click outside).
    pub fn close(&mut self) -> bool {
        self.resize = None;
        self.skin_tones_open = false;
        self.open.take().is_some()
    }

    /// The composer button to draw as selected: the open tab's, while the picker is open for
    /// the composer.
    #[must_use]
    pub fn selected_button(&self) -> Option<InputButton> {
        self.open
            .filter(|open| matches!(open.target, PickTarget::Composer { .. }) && !open.pick_one)
            .map(|_| self.tab.button())
    }

    /// The scroll the shell is to make (the grid's id and the offset), once.
    pub fn take_scroll(&mut self) -> Option<(iced::widget::Id, f32)> {
        self.scroll.take().map(|(tab, y)| (grid_id(tab), y))
    }

    /// Whether the shell is to focus the search field ([`SEARCH_ID`]), once.
    pub fn take_focus(&mut self) -> bool {
        std::mem::take(&mut self.focus)
    }

    /// What to tell the store, once, when the GIFs tab was just shown: start on the default
    /// view, fetching the featured GIFs the first time (`ensureFeaturedLoaded`; the
    /// original's GIF picker starts afresh each time it is shown).
    pub fn take_gifs_shown(&mut self) -> Option<UserAction> {
        std::mem::take(&mut self.gifs_shown).then_some(UserAction::OpenGifView(GifView::Default))
    }

    /// The tab shown: the selected one if it is offered, else the first offered
    /// (`categories.find(…) || categories[0]`).
    #[must_use]
    pub fn shown_tab(&self, app: &App) -> Tab {
        let Some(open) = &self.open else {
            return self.tab;
        };
        let offered = offered(app, open);
        if offered.contains(&self.tab) {
            self.tab
        } else {
            offered.first().copied().unwrap_or(Tab::Emojis)
        }
    }

    /// The size of the grid area under the header: its width (between the rail and the
    /// list padding) and the visible height of its list.
    pub fn grid_viewport(&self, app: &App) -> Size {
        let header = header_height(self.open.as_ref().map(|open| offered(app, open)));
        Size::new(
            emoji_grid::grid_width(self.size.width),
            (self.size.height - 2.0 * BORDER - header - INSPECTOR_HEIGHT).max(0.0),
        )
    }

    /// The size of a masonry tab's list (saved media, GIFs): the popout's width less its
    /// borders and the list's padding, and the height under the header.
    fn masonry_viewport(&self, app: &App) -> Size {
        let header = header_height(self.open.as_ref().map(|open| offered(app, open)));
        Size::new(
            (self.size.width - 2.0 * BORDER - 2.0 * LIST_PADDING_X).max(0.0),
            (self.size.height - 2.0 * BORDER - header).max(0.0),
        )
    }
}

/// The header's height: padding, the tabs when there is more than one, the search bar.
fn header_height(tabs: Option<Vec<Tab>>) -> f32 {
    let with_tabs = tabs.is_some_and(|tabs| tabs.len() > 1);
    let tabs = if with_tabs {
        TAB_HEIGHT + HEADER_PADDING
    } else {
        0.0
    };
    2.0 * HEADER_PADDING + tabs + SEARCH_HEIGHT + BORDER
}

/// What the user did in the picker.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Open for `target` (the hover bar's "Add Reaction", Text chat 29) beside `anchor`.
    Open {
        target: PickTarget,
        anchor: Option<Rectangle>,
    },
    /// Ctrl+E (emoji), Ctrl+S (stickers), Ctrl+G (GIFs, Text chat 28): toggle that tab.
    Shortcut(Tab),
    /// A tab of the header.
    Tab(Tab),
    /// A click outside, or Escape.
    Close,
    /// The keyboard's modifiers changed (Shift keeps the picker open on a pick).
    Modifiers(Modifiers),
    Emoji(emoji_grid::Message),
    Stickers(stickers::Message),
    Memes(memes::Message),
    Gifs(gifs::Message),
    /// Unfold (`true`) or fold the skin tone choices.
    SkinTones(bool),
    SkinTone(flaxative_emoji::SkinTone),
    /// The premium banner's close button.
    DismissBanner,
    /// A resize handle was pressed.
    ResizeStart(Edge),
    /// The pointer moved, in window coordinates, while resizing.
    ResizeMove(Point),
    ResizeEnd,
    /// A click on one of the composer's expression buttons while the picker is open: its
    /// tab, or closing on the tab shown (#414).
    ComposerButton(Tab),
}

/// The emoji picker's model for the open picker: its search, in its channel.
#[must_use]
pub fn emoji_model(app: &App, state: &State) -> EmojiPickerModel {
    emoji_picker(
        app,
        &state.emoji.query,
        &PickerFilter {
            channel_id: state
                .open
                .filter(|open| !open.pick_one)
                .map(|open| open.channel_id),
        },
    )
}

/// The premium upsell banner of the emoji picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Banner {
    pub text: String,
    /// The first four locked guilds, for their icons.
    pub guilds: Vec<Snowflake>,
    /// "+N" after them.
    pub more: usize,
}

/// "Unlock {n} custom emoji(s) from {m} communit(y|ies) with Plutonium." (`EmojiPicker.tsx`,
/// and the stickers' with `noun` "sticker").
#[must_use]
pub fn banner_text(locked: usize, communities: usize, noun: &str) -> String {
    let noun = match (noun, locked) {
        ("emoji", 1) => "custom emoji".to_owned(),
        ("emoji", _) => "custom emojis".to_owned(),
        (other, 1) => other.to_owned(),
        (other, _) => format!("{other}s"),
    };
    let communities_word = if communities == 1 {
        "community"
    } else {
        "communities"
    };
    format!(
        "Unlock {locked} {noun} from {communities} {communities_word} with {PREMIUM_PRODUCT_NAME}."
    )
}

/// The banner over the emoji grid: when the instance offers premium, nothing is searched
/// and some emoji are hidden (`showPremiumUpsell`).
#[must_use]
pub fn banner(app: &App, model: &EmojiPickerModel, query: &str) -> Option<Banner> {
    if !app.session.premium_features || !query.trim().is_empty() || model.locked_count == 0 {
        return None;
    }
    let shown = model.locked_guilds.iter().take(4).copied().collect();
    Some(Banner {
        text: banner_text(model.locked_count, model.locked_guilds.len(), "emoji"),
        guilds: shown,
        more: model.locked_guilds.len().saturating_sub(4),
    })
}

/// The size stored for the picker on this machine, if it was ever resized.
fn stored_size(app: &App) -> Option<(u16, u16)> {
    app.machine.settings.as_ref().and_then(|settings| {
        settings
            .chat_local
            .popout_sizes
            .get(Popout::ExpressionPicker)
    })
}

/// The bounds of the composer's expression buttons, from the one at `anchor` (for `tab`):
/// the shown ones sit side by side, [`InputButton`]'s order, `buttons::SIZE` wide and
/// `buttons::GAP` apart (`TextareaButtons.tsx`).
fn composer_buttons(app: &App, tab: Tab, anchor: Rectangle) -> Vec<(Tab, Rectangle)> {
    use super::composer::buttons;
    let shown: Vec<Tab> = buttons::shown(&app.chat.settings, true)
        .into_iter()
        .filter_map(Tab::from_button)
        .collect();
    let Some(at) = shown.iter().position(|shown| *shown == tab) else {
        return Vec::new();
    };
    let step = anchor.width + buttons::GAP;
    shown
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            #[expect(clippy::cast_precision_loss, reason = "at most four buttons")]
            let offset = (index as f32 - at as f32) * step;
            (
                *tab,
                Rectangle {
                    x: anchor.x + offset,
                    ..anchor
                },
            )
        })
        .collect()
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let mut actions = apply(state, message, app);
    actions.extend(state.take_gifs_shown());
    actions
}

fn apply(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    state.adopt_stored_size(app);
    match message {
        Message::Open { target, anchor } => {
            let channel_id = match target {
                PickTarget::Reaction { channel_id, .. }
                | PickTarget::Composer { channel_id }
                | PickTarget::PollAnswer { channel_id, .. }
                | PickTarget::PollQuestion { channel_id } => channel_id,
            };
            // A reaction shows the emoji tab alone ([`State::shown_tab`]); the composer's
            // tab stays as it was.
            state.open_for(Open {
                channel_id,
                target,
                anchor,
                pick_one: false,
            });
            Vec::new()
        }
        Message::Shortcut(tab) => {
            if let Some(channel) = app.ui.selected_channel {
                let anchor = state.open.and_then(|open| open.anchor);
                state.toggle(channel, tab, anchor);
            }
            Vec::new()
        }
        Message::Tab(tab) => {
            if state.tab != tab {
                state.tab = tab;
                state.skin_tones_open = false;
                state.focus = true;
                state.gifs_shown = tab == Tab::Gifs;
            }
            Vec::new()
        }
        Message::Close => {
            state.close();
            Vec::new()
        }
        Message::Modifiers(modifiers) => {
            state.shift = modifiers.shift();
            Vec::new()
        }
        Message::Emoji(message) => emoji_message(state, message, app),
        Message::Stickers(message) => {
            let Some(open) = state.open else {
                return Vec::new();
            };
            let viewport = state.grid_viewport(app);
            match stickers::update(&mut state.stickers, message, app, open.channel_id, viewport) {
                Some(stickers::Outcome::Pick(sticker_id)) => {
                    if !state.shift {
                        state.close();
                    }
                    vec![UserAction::PickSticker {
                        channel_id: open.channel_id,
                        sticker_id,
                    }]
                }
                Some(stickers::Outcome::Store(action)) => vec![action],
                None => {
                    if let Some(y) = state.stickers.take_jump() {
                        state.scroll = Some((Tab::Stickers, y));
                    }
                    Vec::new()
                }
            }
        }
        Message::Memes(message) => {
            let Some(open) = state.open else {
                return Vec::new();
            };
            match memes::update(&mut state.memes, message) {
                Some(meme_id) => {
                    if !state.shift {
                        state.close();
                    }
                    vec![UserAction::PickMeme {
                        channel_id: open.channel_id,
                        meme_id,
                    }]
                }
                None => Vec::new(),
            }
        }
        Message::Gifs(message) => {
            let Some(open) = state.open else {
                return Vec::new();
            };
            match gifs::update(&mut state.gifs, message, app) {
                gifs::Outcome::Store(actions) => actions,
                gifs::Outcome::Pick(gif_id) => {
                    let shift = state.shift;
                    if !shift {
                        state.close();
                    }
                    vec![UserAction::PickGif {
                        channel_id: open.channel_id,
                        gif_id,
                        shift,
                    }]
                }
                gifs::Outcome::SavedMedia => {
                    state.tab = Tab::Media;
                    state.focus = true;
                    Vec::new()
                }
            }
        }
        Message::SkinTones(open) => {
            state.skin_tones_open = open;
            Vec::new()
        }
        Message::SkinTone(tone) => {
            state.skin_tones_open = false;
            vec![UserAction::SetSkinTone(tone)]
        }
        Message::DismissBanner => {
            state.banner_dismissed = true;
            Vec::new()
        }
        Message::ResizeStart(edge) => {
            state.resize = Some(Resize {
                edge,
                from: state.size,
                origin: None,
            });
            Vec::new()
        }
        Message::ResizeMove(pointer) => {
            if let Some(resize) = &mut state.resize {
                let origin = *resize.origin.get_or_insert(pointer);
                let grow_x = origin.x - pointer.x;
                let grow_y = origin.y - pointer.y;
                let (dx, dy) = match resize.edge {
                    Edge::Top => (0.0, grow_y),
                    Edge::Left => (grow_x, 0.0),
                    Edge::TopLeft => (grow_x, grow_y),
                };
                let requested = Size::new(resize.from.width + dx, resize.from.height + dy);
                // The window is not known here: the view clamps to it as well.
                state.size = clamp_size(requested, Size::new(f32::MAX / 4.0, f32::MAX / 4.0));
            }
            Vec::new()
        }
        Message::ResizeEnd => {
            let Some(resize) = state.resize.take() else {
                return Vec::new();
            };
            if resize.from == state.size {
                return Vec::new();
            }
            // Kept for the next start (`UI_EXPRESSION_PICKER_SIZE`, #414).
            let side = |value: f32| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a size clamped to the window, rounded"
                )]
                let side = value.round().clamp(1.0, f32::from(u16::MAX)) as u16;
                side
            };
            state.size_adopted = true;
            vec![UserAction::Settings(SettingsAction::Local(
                LocalChange::PopoutSize(
                    Popout::ExpressionPicker,
                    side(state.size.width),
                    side(state.size.height),
                ),
            ))]
        }
        Message::ComposerButton(tab) => {
            let Some(open) = state.open else {
                return Vec::new();
            };
            let anchor = state
                .buttons
                .iter()
                .find(|(button, _)| *button == tab)
                .map(|(_, bounds)| *bounds);
            let buttons = std::mem::take(&mut state.buttons);
            state.toggle(open.channel_id, tab, anchor);
            if state.is_open() {
                state.buttons = buttons;
            }
            Vec::new()
        }
    }
}

fn emoji_message(state: &mut State, message: emoji_grid::Message, app: &App) -> Vec<UserAction> {
    let Some(open) = state.open else {
        return Vec::new();
    };
    match message {
        emoji_grid::Message::Pick(section, item) => {
            let model = emoji_model(app, state);
            let Some(cell) = model
                .sections
                .get(section)
                .and_then(|section| section.items.get(item))
                .filter(|cell| !cell.locked)
            else {
                return Vec::new();
            };
            if open.pick_one {
                // `onEmojiSelect`, then the popout closes.
                state.picked = Some(cell.emoji.clone());
                state.close();
                return Vec::new();
            }
            let keep_open = state.shift;
            if !keep_open {
                state.close();
            }
            vec![UserAction::PickEmoji {
                target: open.target,
                emoji: cell.emoji.clone(),
                keep_open,
            }]
        }
        emoji_grid::Message::Arrow(arrow) => {
            let model = emoji_model(app, state);
            let viewport = state.grid_viewport(app);
            let layout = emoji_grid::layout(&model, emoji_grid::columns(viewport.width));
            if let Some((cell, row)) = emoji_grid::step(&layout, state.emoji.hovered, arrow) {
                state.emoji.hovered = Some(cell);
                // Scrolled into view (`onSelectionChange(…, shouldScroll)`).
                let lead = LIST_PADDING_TOP + banner_height(app, state, &model);
                let top = layout.offsets[row] + lead;
                let bottom = layout.offsets[row + 1] + lead;
                let scroll = if top < state.emoji.scroll_y {
                    Some(top)
                } else if bottom > state.emoji.scroll_y + viewport.height {
                    Some((bottom - viewport.height).max(0.0))
                } else {
                    None
                };
                if let Some(y) = scroll {
                    state.emoji.scroll_y = y;
                    state.scroll = Some((Tab::Emojis, y));
                }
            }
            Vec::new()
        }
        emoji_grid::Message::Submit => {
            let model = emoji_model(app, state);
            let cell = state.emoji.hovered.or_else(|| {
                let viewport = state.grid_viewport(app);
                let layout = emoji_grid::layout(&model, emoji_grid::columns(viewport.width));
                emoji_grid::step(&layout, None, emoji_grid::Arrow::Right).map(|(cell, _)| cell)
            });
            match cell {
                Some((section, item)) => {
                    emoji_message(state, emoji_grid::Message::Pick(section, item), app)
                }
                None => Vec::new(),
            }
        }
        emoji_grid::Message::ToggleSection(section) => {
            let model = emoji_model(app, state);
            state.emoji.hovered = None;
            model
                .sections
                .get(section)
                .filter(|section| section.icon != flaxative_core::selectors::SectionIcon::Search)
                .map(|section| UserAction::ToggleEmojiSection(section.id.clone()))
                .into_iter()
                .collect()
        }
        emoji_grid::Message::Jump(section) => {
            let model = emoji_model(app, state);
            let viewport = state.grid_viewport(app);
            let layout = emoji_grid::layout(&model, emoji_grid::columns(viewport.width));
            if let Some(y) = layout.section_offset(section) {
                let y = y + banner_height(app, state, &model);
                state.emoji.scroll_y = y;
                state.scroll = Some((Tab::Emojis, y));
            }
            Vec::new()
        }
        other => {
            emoji_grid::update(&mut state.emoji, other);
            Vec::new()
        }
    }
}

/// The banner's height in the emoji list, when it shows.
fn banner_height(app: &App, state: &State, model: &EmojiPickerModel) -> f32 {
    if state.banner_dismissed || banner(app, model, &state.emoji.query).is_none() {
        0.0
    } else {
        emoji_grid::BANNER_HEIGHT
    }
}

/// The images the open picker shows now: the cells of the rows in view (and the inspector's
/// and the skin tone button's emoji), never the whole dataset.
#[must_use]
pub fn wanted(app: &App, state: &State) -> Vec<Url> {
    let Some(open) = state.open else {
        return Vec::new();
    };
    let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Vec::new();
    };
    let viewport = state.grid_viewport(app);
    match state.shown_tab(app) {
        Tab::Emojis => {
            let model = emoji_model(app, state);
            let offset = banner_height(app, state, &model);
            emoji_grid::wanted(
                &model,
                &state.emoji,
                endpoints,
                viewport,
                offset,
                app.chat.expressions.skin_tone,
            )
        }
        Tab::Stickers => {
            let model = stickers::model(app, Some(open.channel_id), &state.stickers.query);
            stickers::wanted(&model, &state.stickers, endpoints, viewport)
        }
        Tab::Media => memes::wanted(
            app,
            &state.memes,
            Size::new(
                state.size.width - 2.0 * BORDER - 2.0 * LIST_PADDING_X,
                viewport.height,
            ),
        ),
        // Every preview in view loads; [`wanted_animated`] says which play.
        Tab::Gifs => gifs::wanted(
            app,
            &state.gifs,
            &gif_picker(app),
            state.masonry_viewport(app),
        ),
    }
}

/// The animated pictures the open picker plays now: the animated emoji in view and the
/// hovered one, or the previews of the GIF tiles in view (the shell keeps its animation
/// clock running while they show).
#[must_use]
pub fn wanted_animated(app: &App, state: &State) -> Vec<Url> {
    if state.open.is_none() {
        return Vec::new();
    }
    if state.shown_tab(app) == Tab::Emojis {
        let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
            return Vec::new();
        };
        let model = emoji_model(app, state);
        let offset = banner_height(app, state, &model);
        return emoji_grid::wanted_animated(
            &model,
            &state.emoji,
            endpoints,
            state.grid_viewport(app),
            offset,
            media::animate_emoji(app),
        );
    }
    if state.shown_tab(app) != Tab::Gifs {
        return Vec::new();
    }
    gifs::playing(
        app,
        &state.gifs,
        &gif_picker(app),
        state.masonry_viewport(app),
    )
}

/// Whether the picker shows: it is open, and for a composer only while that composer is on
/// screen, the selected channel's or the thread side panel's (#621).
#[must_use]
pub fn shown(app: &App, state: &State) -> bool {
    state.open.is_some_and(|open| match open.target {
        // The pick-one mode belongs to the custom status modal, not to a composer.
        _ if open.pick_one => true,
        PickTarget::Reaction { .. } => true,
        PickTarget::PollAnswer { .. } | PickTarget::PollQuestion { .. } => true,
        PickTarget::Composer { channel_id } => {
            app.ui.selected_channel == Some(channel_id)
                || super::threads::panel::model(app)
                    .is_some_and(|panel| panel.thread_id == channel_id)
        }
    })
}

/// `base` with the picker over it while it is open for the channel shown; `map` makes its
/// messages `base`'s. Always a stack with `base` first, open or not: the picker opening or
/// closing then leaves the screen's widget state alone (the message list keeps its scroll
/// position instead of starting again at its end, #1515), as `menus::over` does (#647).
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    map: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some(open) = state.open.filter(|_| shown(app, state)) else {
        return stack![base].into();
    };
    let close = map(Message::Close);
    let resizing = state.resize.is_some();
    let map_placed = map.clone();
    let placed = responsive(move |window| {
        let size = clamp_size(state.size, window);
        let at = place(open.anchor, size, window);
        // The emoji and sticker grids' arrow keys work wherever the focus is
        // (`usePickerGridKeyboard`'s document listener, #414).
        let shown = state.shown_tab(app);
        let popout = crate::widgets::key_intercept::intercept(
            popout(app, state, media, size),
            move |key, modifiers| {
                if modifiers.command() || modifiers.alt() {
                    return None;
                }
                let arrow = emoji_grid::Arrow::of(key)?;
                match shown {
                    Tab::Emojis => Some(Message::Emoji(emoji_grid::Message::Arrow(arrow))),
                    Tab::Stickers => Some(Message::Stickers(stickers::Message::Arrow(arrow))),
                    Tab::Gifs | Tab::Media => None,
                }
            },
        )
        .map(map_placed.clone());
        container(opaque(popout))
            .padding(Padding {
                top: at.y,
                left: at.x,
                ..Padding::ZERO
            })
            .width(Fill)
            .height(Fill)
            .into()
    });
    // A click anywhere else closes it (`disableBackdrop`, but a click outside closes).
    let backdrop = mouse_area(space().width(Fill).height(Fill))
        .on_press(close.clone())
        .on_right_press(close)
        .interaction(mouse::Interaction::Idle);
    // Nothing of the screen under the picker floats over it (#660).
    let base = crate::widgets::covered::covered(base);
    let mut layers = stack![base, backdrop].width(Fill).height(Fill);
    // The composer's expression buttons stay live: a click on one switches the tab instead
    // of closing the picker (#414).
    for (tab, bounds) in &state.buttons {
        let press = map(Message::ComposerButton(*tab));
        layers = layers.push(
            container(
                mouse_area(space().width(bounds.width).height(bounds.height))
                    .on_press(press)
                    .interaction(mouse::Interaction::Pointer),
            )
            .padding(Padding {
                top: bounds.y.max(0.0),
                left: bounds.x.max(0.0),
                ..Padding::ZERO
            }),
        );
    }
    layers = layers.push(placed);
    if resizing {
        // While resizing, the whole window follows the pointer.
        let map = map.clone();
        let end = map(Message::ResizeEnd);
        layers = layers.push(
            mouse_area(space().width(Fill).height(Fill))
                .on_move(move |point| map(Message::ResizeMove(point)))
                .on_release(end)
                .interaction(mouse::Interaction::ResizingDiagonallyDown),
        );
    }
    layers.into()
}

/// The popout at `size`.
fn popout<'a>(
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    size: Size,
) -> Element<'a, Message> {
    let Some(open) = state.open else {
        return space().into();
    };
    let offered = offered(app, &open);
    let tab = state.shown_tab(app);
    let mut header = column![].spacing(HEADER_PADDING).padding(HEADER_PADDING);
    if offered.len() > 1 {
        let mut list = Row::new().spacing(8.0);
        for candidate in &offered {
            list = list.push(tab_button(*candidate, *candidate == tab));
        }
        header = header.push(list);
    }
    let viewport = Size::new(
        emoji_grid::grid_width(size.width),
        (size.height - 2.0 * BORDER - header_height(Some(offered.clone())) - INSPECTOR_HEIGHT)
            .max(0.0),
    );
    let (search, body): (Element<'a, Message>, Element<'a, Message>) = match tab {
        Tab::Emojis => {
            let model = emoji_model(app, state);
            let banner = (!state.banner_dismissed)
                .then(|| banner(app, &model, &state.emoji.query))
                .flatten();
            (
                emoji_grid::search_bar(app, state, media),
                emoji_grid::view(app, model, banner, state, media, viewport),
            )
        }
        Tab::Stickers => {
            let model = stickers::model(app, Some(open.channel_id), &state.stickers.query);
            (
                stickers::search_bar(&state.stickers).map(Message::Stickers),
                stickers::view(app, model, &state.stickers, media, viewport).map(Message::Stickers),
            )
        }
        Tab::Media => (
            memes::header(&state.memes).map(Message::Memes),
            memes::view(
                app,
                &state.memes,
                media,
                Size::new(
                    size.width - 2.0 * BORDER - 2.0 * LIST_PADDING_X,
                    size.height - 2.0 * BORDER - header_height(Some(offered.clone())),
                ),
            )
            .map(Message::Memes),
        ),
        Tab::Gifs => {
            let model = gif_picker(app);
            (
                gifs::header(&model).map(Message::Gifs),
                gifs::view(
                    app,
                    model,
                    &state.gifs,
                    media,
                    Size::new(
                        size.width - 2.0 * BORDER - 2.0 * LIST_PADDING_X,
                        size.height - 2.0 * BORDER - header_height(Some(offered.clone())),
                    ),
                )
                .map(Message::Gifs),
            )
        }
    };
    header = header.push(search);
    let header = container(header).width(Fill);
    let divider =
        container(space().height(BORDER).width(Fill)).style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_hover.into()),
            ..container::Style::default()
        });
    let content = container(body).width(Fill).height(Fill).style(surface(
        Part::ExpressionContent,
        |theme: &Theme| container::Style {
            background: Some(theme.colors().background_primary.into()),
            ..container::Style::default()
        },
    ));
    let card = container(column![header, divider, content])
        .width(size.width)
        .height(size.height)
        .clip(true)
        .style(surface(Part::ExpressionPicker, |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                border: iced::Border {
                    color: colors.background_modifier_accent,
                    width: BORDER,
                    radius: 8.0.into(),
                },
                ..container::Style::default()
            }
        }))
        .on_glass(Part::ExpressionPicker, 8.0);
    // The handles on the moving edges: top, left and their corner.
    let handle = |edge: Edge, width: iced::Length, height: iced::Length| {
        let interaction = match edge {
            Edge::Top => mouse::Interaction::ResizingVertically,
            Edge::Left => mouse::Interaction::ResizingHorizontally,
            Edge::TopLeft => mouse::Interaction::ResizingDiagonallyDown,
        };
        mouse_area(Space::new().width(width).height(height))
            .on_press(Message::ResizeStart(edge))
            .interaction(interaction)
    };
    let layers = stack![
        card,
        column![
            row![
                handle(Edge::TopLeft, HANDLE.into(), HANDLE.into()),
                handle(Edge::Top, Fill, HANDLE.into()),
            ],
            handle(Edge::Left, HANDLE.into(), Fill),
        ]
        .width(size.width)
        .height(size.height),
    ];
    if tab != Tab::Emojis || !state.skin_tones_open {
        return layers.into();
    }
    // The unfolded skin tones over the search bar's button; a click elsewhere folds them.
    let tabs_height = if offered.len() > 1 {
        TAB_HEIGHT + HEADER_PADDING
    } else {
        0.0
    };
    let top =
        BORDER + HEADER_PADDING + tabs_height + (SEARCH_HEIGHT - emoji_grid::SKIN_BUTTON) / 2.0
            - 4.0;
    layers
        .push(
            mouse_area(space().width(size.width).height(size.height))
                .on_press(Message::SkinTones(false)),
        )
        .push(skin_tone::options_view(
            app,
            app.chat.expressions.skin_tone,
            media,
            top,
            BORDER + HEADER_PADDING - 4.0,
        ))
        .into()
}

/// A tab of the header (`.tab`, `.tabActive`, `.tabInactive`).
fn tab_button<'a>(tab: Tab, selected: bool) -> Element<'a, Message> {
    button(
        text(tab.label())
            .size(14.0)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_SEMIBOLD),
    )
    .padding([4.0, 8.0])
    .on_press(Message::Tab(tab))
    .style(move |theme: &Theme, status| {
        let colors = theme.colors();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = if selected {
            Some(colors.background_modifier_selected.into())
        } else if hovered {
            Some(colors.background_modifier_hover.into())
        } else {
            None
        };
        button::Style {
            background,
            text_color: if selected || hovered {
                colors.text_primary
            } else {
                colors.text_primary_muted
            },
            border: iced::border::rounded(theme.tokens().radii.md),
            ..button::Style::default()
        }
    })
    .into()
}
