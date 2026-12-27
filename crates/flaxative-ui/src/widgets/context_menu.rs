//! The client's context menu, with the look of the web app's
//! (`fork:fluxer_app/src/features/ui/action_menu/{ContextMenu,MenuItem}.module.css`): a
//! bordered card of rows (actions, checkboxes, submenus, separators, or a custom row such as
//! a slider) that opens at the cursor and closes on Escape or a click anywhere outside it.
//!
//! [`view`] draws a [`Menu`] over the screen it belongs to. The card is as wide as its widest
//! row (`width: max-content`), at least [`MIN_WIDTH`] and at most [`MAX_WIDTH`] or the window
//! less 1.5 rem; a label that does not fit ends in an ellipsis, it never wraps. A row may
//! show a hint under its label, an icon at its end, or be disabled. Where the menu opens is
//! in window coordinates: [`CURSOR_OFFSET`] under the cursor, flipped above it when it does
//! not fit below, kept [`EDGE_PADDING`] inside the window (`ContextMenu.tsx:66-68`). A
//! submenu opens [`SUBMENU_OFFSET`] past its row's edge as Base UI's submenu positioner
//! places it: on the right, its top at the row's, else its bottom at the row's bottom, else
//! the same on the left, else (neither side has room) under or above the row; it is moved
//! back inside the window only along the row's edge, so it never covers its row. It opens
//! while its row is hovered, and a click on the row either acts
//! ([`Item::Submenu::on_press`], the mute rows) or opens it. Which one is open is view state
//! the caller keeps ([`Menu::open_submenu`]). Escape is the window's: the caller closes the
//! menu when the window reports it.
//!
//! Where the cards go is decided when the menu opens (and when the window changes size),
//! not each frame: the main card stays put while the menu is open (moved only to stay
//! inside the window should its rows grow), and a submenu keeps the side it took while it
//! is open. On its way from a row into the submenu the cursor may cross the gap and the
//! main card's other rows without closing it: while it is over the submenu, or inside the
//! triangle from where it left the row to the submenu's near edge (floating-ui's
//! `safePolygon`), the main card does not see it (#594).
//!
//! Menus are drawn in the window: iced overlays are part of the window's surface, and
//! Wayland gives no way to place a popup window of our own at a chosen position, so a menu
//! near an edge stays inside, as the web app's do.
//!
//! Nothing here knows what the menu is for: the message, channel, guild, user and voice
//! participant menus are all built from it.

use flaxative_core::theme_css::Part;
use iced::advanced::text::{self as core_text, Paragraph as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::alignment;
use iced::widget::text::{Alignment, LineHeight, Shaping, Wrapping};
use iced::widget::{Column, button, column, container, mouse_area, row, space, stack, svg, text};
use iced::{
    Center, Color, Element as IcedElement, Event, Fill, Length, Padding, Pixels, Point, Rectangle,
    Size, Vector, border, mouse,
};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS, FONT_SANS_MEDIUM};
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::widgets::glass::OnGlass as _;
use crate::widgets::inline_flow::measure_text;

/// `.contextMenu { min-width: min(13rem, 100vw - 1.5rem) }`.
pub const MIN_WIDTH: f32 = 208.0;
/// `.contextMenu { max-width: min(21.5rem, 100vw - 1.5rem) }`.
pub const MAX_WIDTH: f32 = 344.0;
/// The card's width when its rows are narrower than [`MIN_WIDTH`], which most menus are:
/// what a caller placing a menu beside something reserves for it.
pub const WIDTH: f32 = MIN_WIDTH;
/// `CONTEXT_MENU_EDGE_PADDING`: how far from the window's edges a menu stays.
pub const EDGE_PADDING: f32 = 12.0;
/// `CONTEXT_MENU_OFFSET`: how far under (or above) the cursor the menu opens.
pub const CURSOR_OFFSET: f32 = 4.0;
/// `SUBMENU_OFFSET`: how far past its row's edge a submenu opens.
pub const SUBMENU_OFFSET: f32 = 10.0;
/// The id the cards of an open menu report to a widget operation (`Operation::container`),
/// main card first, so tests can find them wherever the menu is drawn.
pub const CARD_ID: &str = "context-menu-card";
/// `.contextMenu { padding: 0.375rem }`.
const CARD_PADDING: f32 = 6.0;
/// `.contextMenu { border: 0.0625rem solid; border-radius: 0.5rem }`.
const CARD_BORDER: f32 = 1.0;
const CARD_RADIUS: f32 = 8.0;
/// From the card's edge to its rows.
const CARD_INSET: f32 = CARD_PADDING + CARD_BORDER;
/// `.item { min-height: 2rem }`.
pub const ITEM_HEIGHT: f32 = 32.0;
/// `.item { padding: 0.3125rem 0.5rem; border: 0.0625rem solid transparent }`.
const ITEM_PADDING: Padding = Padding {
    top: 6.0,
    right: 9.0,
    bottom: 6.0,
    left: 9.0,
};
/// `.item { border-radius: 0.375rem }`.
const ITEM_RADIUS: f32 = 6.0;
/// `.item { font-size: 0.8125rem; line-height: 1.125rem }`.
const LABEL_SIZE: f32 = 13.0;
const LABEL_LINE_HEIGHT: f32 = 18.0;
/// `.item { gap: 0.5rem }` between the label column and the end column (`grid-template-columns:
/// 1fr auto`: the gap is there even when the end column is empty).
const ITEM_GAP: f32 = 8.0;
/// `.itemIcon`, `.checkboxIndicator { width: 1.125rem }`.
const ICON_SIZE: f32 = 18.0;
/// `.submenuCaret { width: 0.875rem }`.
const CARET_SIZE: f32 = 14.0;
/// `.itemHint { font-size: 0.75rem; line-height: 1rem; margin-top: 0.0625rem; max-width: 20rem }`.
const HINT_SIZE: f32 = 12.0;
const HINT_LINE_HEIGHT: f32 = 16.0;
const HINT_MARGIN: f32 = 1.0;
const HINT_MAX_WIDTH: f32 = 320.0;
/// `.item.disabled { opacity: 0.5 }`.
const DISABLED_OPACITY: f32 = 0.5;
/// `.checkbox { width: 1rem; border-radius: 0.25rem }`.
const CHECKBOX_SIZE: f32 = 16.0;
const CHECKBOX_RADIUS: f32 = 4.0;
/// `.roleIcon { width: 0.75rem; height: 0.75rem; border-radius: 50% }`, `.roleContainer
/// { gap: 0.5rem }` (`GuildMemberMenuItems.module.css`).
const SWATCH_SIZE: f32 = 12.0;
/// `.separator { height: 0.0625rem; margin: 0.25rem 0.125rem; opacity: 0.55 }`.
const SEPARATOR_PADDING: Padding = Padding {
    top: 4.0,
    right: 2.0,
    bottom: 4.0,
    left: 2.0,
};
const SEPARATOR_OPACITY: f32 = 0.55;
/// The height a separator takes.
pub const SEPARATOR_HEIGHT: f32 = 1.0 + 8.0;
/// What `text-overflow: ellipsis` ends a cut label with.
const ELLIPSIS: char = '…';

/// One row of a [`Menu`].
pub enum Item<'a, Message> {
    /// A row that does something when clicked. `danger` draws it in the danger colour;
    /// `hint` is a line of smaller text under the label (`.itemHint`), `icon` an icon at the
    /// row's end (`.itemIcon`); a `disabled` row is drawn faded and does nothing.
    Action {
        label: String,
        on_press: Message,
        danger: bool,
        hint: Option<String>,
        disabled: bool,
        icon: Option<IconName>,
    },
    /// A row with a checkbox at its end.
    Toggle {
        label: String,
        checked: bool,
        on_toggle: Message,
    },
    /// A checkbox row of a role list ("Roles ▸" of the member menu, `ManageRolesMenuItem`):
    /// the role's colour dot (`.roleIcon`, 0.75 rem, when it has a colour) before its name,
    /// the checkbox at the end. A `disabled` row is drawn faded and does nothing.
    Check {
        label: String,
        checked: bool,
        disabled: bool,
        swatch: Option<Color>,
        on_toggle: Message,
    },
    /// A row with a caret that opens `items` next to the menu while it is hovered. A click
    /// on it sends `on_press` when there is one (the original's `onTriggerSelect`: "Mute
    /// channel" mutes until turned back on) and otherwise opens or closes the submenu; a
    /// click on the caret always opens or closes it.
    Submenu {
        label: String,
        items: Vec<Item<'a, Message>>,
        on_press: Option<Message>,
    },
    /// A [`Item::Submenu`] with a line of smaller text under its label (`SubMenu`'s
    /// `hint`, `ContextMenu.tsx:539`): the camera menu's "Camera" names the camera in use.
    /// A click opens or closes the submenu.
    HintedSubmenu {
        label: String,
        hint: String,
        items: Vec<Item<'a, Message>>,
    },
    /// Anything else, such as a slider, `height` pixels tall (for placing submenus).
    Custom {
        content: Element<'a, Message>,
        height: f32,
    },
    /// A [`Item::Custom`] that asks for `width` (its `max-content` width, padding included),
    /// as a row of text does: the stream settings' radios and switches with a line of
    /// subtext.
    Wide {
        content: Element<'a, Message>,
        height: f32,
        width: f32,
    },
    /// A thin line between groups of rows.
    Separator,
}

impl<Message> Item<'_, Message> {
    /// The label, the hint and the width of the end column of a row of text.
    fn text_parts(&self) -> Option<(&str, Option<&str>, f32)> {
        match self {
            Self::Action {
                label, hint, icon, ..
            } => Some((label, hint.as_deref(), icon.map_or(0.0, |_| ICON_SIZE))),
            Self::Toggle { label, .. } | Self::Check { label, .. } => {
                Some((label, None, ICON_SIZE))
            }
            Self::Submenu { label, .. } => Some((label, None, CARET_SIZE)),
            Self::HintedSubmenu { label, hint, .. } => Some((label, Some(hint), CARET_SIZE)),
            Self::Custom { .. } | Self::Wide { .. } | Self::Separator => None,
        }
    }

    /// The width the row asks for (its `max-content` width); rows that fill whatever they
    /// are given ask for none.
    fn natural_width(&self) -> f32 {
        let swatch = match self {
            Self::Check {
                swatch: Some(_), ..
            } => SWATCH_SIZE + ITEM_GAP,
            _ => 0.0,
        };
        if let Self::Wide { width, .. } = self {
            return *width;
        }
        swatch
            + self.text_parts().map_or(0.0, |(label, hint, end)| {
                let hint = hint.map_or(0.0, |hint| hint_width(hint).min(HINT_MAX_WIDTH));
                ITEM_PADDING.left
                    + label_width(label).max(hint)
                    + ITEM_GAP
                    + end
                    + ITEM_PADDING.right
            })
    }

    /// The height the row takes in a card `card_width` wide.
    fn height(&self, card_width: f32) -> f32 {
        match self {
            Self::Custom { height, .. } | Self::Wide { height, .. } => *height,
            Self::Separator => SEPARATOR_HEIGHT,
            _ => match self.text_parts() {
                Some((_, Some(hint), end)) => {
                    let lines = hint_height(hint, hint_room(card_width, end));
                    let content = LABEL_LINE_HEIGHT + HINT_MARGIN + lines;
                    (ITEM_PADDING.top + content + ITEM_PADDING.bottom).max(ITEM_HEIGHT)
                }
                _ => ITEM_HEIGHT,
            },
        }
    }
}

/// The width of a card of `items`: its widest row, between [`MIN_WIDTH`] and [`MAX_WIDTH`]
/// (the window can narrow it further, see [`view`]).
pub fn card_width<Message>(items: &[Item<'_, Message>]) -> f32 {
    let widest = items.iter().map(Item::natural_width).fold(0.0, f32::max);
    (widest + 2.0 * CARD_INSET).clamp(MIN_WIDTH, MAX_WIDTH)
}

/// The anchor that puts a card of `items` with its top-right corner [`CURSOR_OFFSET`] under
/// `corner` (`align: 'top-right'`): `openFromElementBottomRight` passes a button's
/// bottom-right corner, so the menu opens under the button, its right edge on the button's.
#[must_use]
pub fn top_right_anchor<Message>(corner: Point, items: &[Item<'_, Message>]) -> Point {
    Point::new(corner.x - card_width(items), corner.y)
}

/// The room a row's label has in a card `card_width` wide, with an end column `end` wide.
fn label_room(card_width: f32, end: f32) -> f32 {
    card_width - 2.0 * CARD_INSET - ITEM_PADDING.left - ITEM_PADDING.right - ITEM_GAP - end
}

/// The width a hint wraps at.
fn hint_room(card_width: f32, end: f32) -> f32 {
    label_room(card_width, end).clamp(0.0, HINT_MAX_WIDTH)
}

fn label_width(label: &str) -> f32 {
    measure_text(label, FONT_SANS_MEDIUM, LABEL_SIZE).ceil()
}

fn hint_width(hint: &str) -> f32 {
    measure_text(hint, FONT_SANS, HINT_SIZE).ceil()
}

type Paragraph = <iced::Renderer as core_text::Renderer>::Paragraph;

/// The height of `hint` wrapped at `width` (`overflow-wrap: anywhere`).
fn hint_height(hint: &str, width: f32) -> f32 {
    Paragraph::with_text(core_text::Text {
        content: hint,
        bounds: Size::new(width.max(1.0), f32::INFINITY),
        size: Pixels(HINT_SIZE),
        line_height: LineHeight::Absolute(Pixels(HINT_LINE_HEIGHT)),
        font: FONT_SANS,
        align_x: Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::WordOrGlyph,
    })
    .min_bounds()
    .height
    .max(HINT_LINE_HEIGHT)
}

/// `label` as it fits in `room` on one line: whole, or cut and ended with an ellipsis
/// (`white-space: nowrap; text-overflow: ellipsis`).
fn ellipsize(label: String, room: f32) -> String {
    if label_width(&label) <= room {
        return label;
    }
    let ends: Vec<usize> = label
        .char_indices()
        .map(|(index, _)| index)
        .skip(1)
        .chain([label.len()])
        .collect();
    let cut = |end: usize| format!("{}{ELLIPSIS}", label[..end].trim_end());
    // The longest prefix that fits with the ellipsis: fitting shrinks as the prefix grows.
    let fits = ends.partition_point(|&end| label_width(&cut(end)) <= room);
    match fits {
        0 => ELLIPSIS.to_string(),
        fits => cut(ends[fits - 1]),
    }
}

/// A context menu: its rows, where it opens and what the caller is told.
pub struct Menu<'a, Message> {
    pub items: Vec<Item<'a, Message>>,
    /// Where the cursor was, in window coordinates: the menu opens [`CURSOR_OFFSET`] under it.
    pub anchor: Point,
    /// The index in `items` of the submenu that is open.
    pub open_submenu: Option<usize>,
    /// Asks to open a submenu, or with `None` to close it.
    pub on_submenu: Box<dyn Fn(Option<usize>) -> Message + 'a>,
    /// Asks to close the menu: a click outside it.
    pub on_close: Message,
}

/// `base` with `menu` open over it. A click anywhere outside the menu (left or right) sends
/// [`Menu::on_close`] and goes no further; while the menu is open nothing under it reacts to
/// the cursor.
pub fn view<'a, Message: Clone + 'a>(
    base: impl Into<Element<'a, Message>>,
    menu: Menu<'a, Message>,
) -> Element<'a, Message> {
    let Menu {
        items,
        anchor,
        open_submenu,
        on_submenu,
        on_close,
    } = menu;

    let backdrop = mouse_area(space().width(Fill).height(Fill))
        .on_press(on_close.clone())
        .on_right_press(on_close)
        .interaction(mouse::Interaction::Idle);

    let width = card_width(&items);
    // Where the open submenu's row is, from the top of the rows.
    let mut submenu = None;
    let mut offset = 0.0;
    let mut rows = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let height = item.height(width);
        let item = match item {
            Item::Submenu {
                label,
                items,
                on_press,
            } => Ok((label, None, items, on_press)),
            Item::HintedSubmenu { label, hint, items } => Ok((label, Some(hint), items, None)),
            other => Err(other),
        };
        match item {
            Ok((label, hint, items, on_press)) => {
                let open = open_submenu == Some(index);
                if open {
                    submenu = Some((
                        SubmenuRow {
                            index,
                            top: offset,
                            height,
                        },
                        items,
                    ));
                }
                let toggle = on_submenu(if open { None } else { Some(index) });
                let (press, caret) = match on_press {
                    Some(on_press) => (on_press, Some(toggle)),
                    None => (toggle, None),
                };
                let row = item_row(
                    Row {
                        label,
                        hint,
                        end: End::Caret(caret),
                        look: Look {
                            highlighted: open,
                            ..Look::default()
                        },
                        on_press: Some(press),
                        height,
                    },
                    width,
                );
                rows.push(mouse_area(row).on_enter(on_submenu(Some(index))).into());
            }
            Err(other) => {
                // Hovering another row closes an open submenu, as the web app's does. The
                // row is in a mouse area whether or not a submenu is open, so it keeps its
                // state when one opens or closes.
                let row = mouse_area(plain_row(other, width, height));
                rows.push(match open_submenu {
                    Some(_) => row.on_enter(on_submenu(None)).into(),
                    None => row.into(),
                });
            }
        }
        offset += height;
    }

    let mut cards = vec![card(Part::ContextMenu, rows)];
    let mut widths = vec![width];
    let mut open_row = None;
    if let Some((row, items)) = submenu {
        let width = card_width(&items);
        let rows = items
            .into_iter()
            .map(|item| {
                let height = item.height(width);
                plain_row(item, width, height)
            })
            .collect();
        cards.push(card(Part::Submenu, rows));
        widths.push(width);
        open_row = Some(row);
    }

    stack![
        // Nothing of the screen under the menu floats over it: the hover bar of a message
        // is an iced overlay, which a stack draws over every layer (#660).
        crate::widgets::covered::covered(base.into()),
        backdrop,
        Element::from(Anchored {
            cards,
            widths,
            anchor,
            submenu: open_row,
        }),
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

/// A row that is not an open-able submenu (a submenu's own rows are never submenus).
fn plain_row<'a, Message: Clone + 'a>(
    item: Item<'a, Message>,
    width: f32,
    height: f32,
) -> Element<'a, Message> {
    match item {
        Item::Action {
            label,
            on_press,
            danger,
            hint,
            disabled,
            icon,
        } => item_row(
            Row {
                label,
                hint,
                end: icon.map_or(End::None, End::Icon),
                look: Look {
                    danger,
                    disabled,
                    highlighted: false,
                },
                on_press: (!disabled).then_some(on_press),
                height,
            },
            width,
        ),
        Item::Toggle {
            label,
            checked,
            on_toggle,
        } => item_row(
            Row {
                label,
                hint: None,
                end: End::Checkbox(checked),
                look: Look::default(),
                on_press: Some(on_toggle),
                height,
            },
            width,
        ),
        Item::Check {
            label,
            checked,
            disabled,
            swatch,
            on_toggle,
        } => check_row(label, checked, disabled, swatch, on_toggle, width, height),
        // Not nested: drawn as a row that does what its own click does, if anything.
        Item::Submenu {
            label, on_press, ..
        } => item_row(
            Row {
                label,
                hint: None,
                end: End::Caret(None),
                look: Look::default(),
                on_press,
                height,
            },
            width,
        ),
        Item::HintedSubmenu { label, hint, .. } => item_row(
            Row {
                label,
                hint: Some(hint),
                end: End::Caret(None),
                look: Look::default(),
                on_press: None,
                height,
            },
            width,
        ),
        Item::Custom { content, height }
        | Item::Wide {
            content, height, ..
        } => container(content)
            .width(Fill)
            .height(Length::Fixed(height))
            .into(),
        Item::Separator => container(container(space().width(Fill).height(1.0)).style(
            |theme: &Theme| {
                container::Style {
                    background: Some(
                        Color {
                            a: SEPARATOR_OPACITY,
                            ..theme.colors().background_modifier_accent
                        }
                        .into(),
                    ),
                    ..container::Style::default()
                }
            },
        ))
        .padding(SEPARATOR_PADDING)
        .into(),
    }
}

/// What a row shows at its end.
enum End<Message> {
    None,
    Icon(IconName),
    /// The submenu caret; with a message, a click on it sends that rather than the row's.
    Caret(Option<Message>),
    Checkbox(bool),
}

impl<Message> End<Message> {
    fn width(&self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Icon(_) | Self::Checkbox(_) => ICON_SIZE,
            Self::Caret(_) => CARET_SIZE,
        }
    }
}

/// How a row looks: `.danger`, `.disabled`, and drawn hovered while its submenu is open.
#[derive(Clone, Copy, Default)]
struct Look {
    danger: bool,
    disabled: bool,
    highlighted: bool,
}

impl Look {
    /// `currentColor` of the row: its label and icon.
    fn color(self, theme: &Theme) -> Color {
        let colors = theme.colors();
        if self.disabled {
            // `.item.disabled { color: --interactive-muted; opacity: 0.5 }`.
            faded(colors.interactive_muted)
        } else if self.danger {
            // `--context-menu-danger-text`: `--status-danger` 78 % with `--text-primary` 22 %.
            mix(colors.status_danger, colors.text_primary, 0.78)
        } else {
            colors.text_primary
        }
    }

    /// `color` faded as the row is.
    fn fade(self, color: Color) -> Color {
        if self.disabled { faded(color) } else { color }
    }
}

fn faded(color: Color) -> Color {
    Color {
        a: color.a * DISABLED_OPACITY,
        ..color
    }
}

/// One row of text.
struct Row<Message> {
    label: String,
    hint: Option<String>,
    end: End<Message>,
    look: Look,
    on_press: Option<Message>,
    height: f32,
}

/// `.item`: the label (with its hint under it), what is at its end, and the hover
/// background, in a card `card_width` wide.
fn item_row<'a, Message: Clone + 'a>(row: Row<Message>, card_width: f32) -> Element<'a, Message> {
    let Row {
        label,
        hint,
        end,
        look,
        on_press,
        height,
    } = row;
    let end_width = end.width();
    let label = text(ellipsize(label, label_room(card_width, end_width)))
        .size(LABEL_SIZE)
        .line_height(Pixels(LABEL_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .shaping(Shaping::Advanced)
        .wrapping(Wrapping::None)
        .width(Fill);
    let label: Element<'a, Message> = match hint {
        // `.itemLabelContainer`: the label, then `.itemHint`.
        Some(hint) => column![
            container(label).width(Fill).clip(true),
            space().height(HINT_MARGIN),
            container(
                text(hint)
                    .size(HINT_SIZE)
                    .line_height(Pixels(HINT_LINE_HEIGHT))
                    .font(FONT_SANS)
                    .shaping(Shaping::Advanced)
                    .wrapping(Wrapping::WordOrGlyph)
                    .style(move |theme: &Theme| text::Style {
                        color: Some(look.fade(theme.colors().text_tertiary_muted)),
                    }),
            )
            .width(Length::Fixed(hint_room(card_width, end_width))),
        ]
        .width(Fill)
        .into(),
        None => container(label).width(Fill).clip(true).into(),
    };
    let end: Option<Element<'a, Message>> = match end {
        End::None => None,
        End::Icon(name) => Some(
            svg(icons::svg(name))
                .width(ICON_SIZE)
                .height(ICON_SIZE)
                .style(move |theme: &Theme, _| svg::Style {
                    color: Some(look.color(theme)),
                })
                .into(),
        ),
        End::Caret(toggle) => {
            // `.submenuCaret { color: --text-tertiary }`.
            let caret = svg(icons::svg(IconName::CaretRight))
                .width(CARET_SIZE)
                .height(CARET_SIZE)
                .style(move |theme: &Theme, _| svg::Style {
                    color: Some(look.fade(theme.colors().text_tertiary)),
                });
            Some(match toggle {
                Some(toggle) => mouse_area(caret).on_press(toggle).into(),
                None => caret.into(),
            })
        }
        End::Checkbox(checked) => Some(checkbox(checked, look)),
    };
    let content = row![label].push(end).spacing(ITEM_GAP).align_y(Center);
    button(container(content).height(Fill).align_y(Center))
        .width(Fill)
        .height(Length::Fixed(height))
        .padding(ITEM_PADDING)
        .on_press_maybe(on_press)
        .style(move |theme: &Theme, status| item_style(theme, status, look))
        .into()
}

/// A [`Item::Check`] row: the swatch and the label, the checkbox at the end; faded and inert
/// when `disabled` (`.roleDisabled { opacity: 0.5 }`, the checkbox item's `.disabled`).
fn check_row<'a, Message: Clone + 'a>(
    label: String,
    checked: bool,
    disabled: bool,
    swatch: Option<Color>,
    on_toggle: Message,
    card_width: f32,
    height: f32,
) -> Element<'a, Message> {
    let look = Look {
        disabled,
        ..Look::default()
    };
    let swatch_width = swatch.map_or(0.0, |_| SWATCH_SIZE + ITEM_GAP);
    let label = text(ellipsize(
        label,
        label_room(card_width, ICON_SIZE) - swatch_width,
    ))
    .size(LABEL_SIZE)
    .line_height(Pixels(LABEL_LINE_HEIGHT))
    .font(FONT_SANS_MEDIUM)
    .shaping(Shaping::Advanced)
    .wrapping(Wrapping::None)
    .width(Fill)
    .style(move |theme: &Theme| text::Style {
        color: Some(look.color(theme)),
    });
    let dot = swatch.map(|color| {
        container(space().width(SWATCH_SIZE).height(SWATCH_SIZE)).style(move |_: &Theme| {
            container::Style {
                background: Some(look.fade(color).into()),
                border: border::rounded(SWATCH_SIZE / 2.0),
                ..container::Style::default()
            }
        })
    });
    let content = row![]
        .push(dot)
        .push(container(label).width(Fill).clip(true))
        .push(checkbox(checked, look))
        .spacing(ITEM_GAP)
        .align_y(Center);
    button(container(content).height(Fill).align_y(Center))
        .width(Fill)
        .height(Length::Fixed(height))
        .padding(ITEM_PADDING)
        .on_press_maybe((!disabled).then_some(on_toggle))
        .style(move |theme: &Theme, status| item_style(theme, status, look))
        .into()
}

/// `.checkboxIndicator`: an outlined square, filled with a tick when checked.
fn checkbox<'a, Message: 'a>(checked: bool, look: Look) -> Element<'a, Message> {
    let tick: Element<'a, Message> = if checked {
        svg(icons::svg(IconName::Check))
            .width(CHECKBOX_SIZE - 4.0)
            .height(CHECKBOX_SIZE - 4.0)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(look.fade(theme.colors().text_on_brand_primary)),
            })
            .into()
    } else {
        space().into()
    };
    container(
        container(tick)
            .center(Length::Fixed(CHECKBOX_SIZE))
            .style(move |theme: &Theme| {
                let colors = theme.colors();
                // `.checkboxChecked { background: --brand-primary }`, else
                // `--form-surface-background` with a `--background-modifier-accent` border.
                let (background, border_color) = if checked {
                    (colors.brand_primary, colors.brand_primary)
                } else {
                    (
                        crate::theme::palette::form_surface(theme),
                        colors.background_modifier_accent,
                    )
                };
                container::Style {
                    background: Some(look.fade(background).into()),
                    border: border::rounded(CHECKBOX_RADIUS)
                        .width(1.0)
                        .color(look.fade(border_color)),
                    ..container::Style::default()
                }
            }),
    )
    .center(Length::Fixed(ICON_SIZE))
    .into()
}

/// `.item`, `.item:hover`, `.item.danger` and `.item.disabled` (never hovered).
fn item_style(theme: &Theme, status: button::Status, look: Look) -> button::Style {
    let colors = theme.colors();
    let hovered = !look.disabled
        && (look.highlighted
            || matches!(status, button::Status::Hovered | button::Status::Pressed));
    // `--surface-interactive-hover-bg`; for a danger row 6 % of `--status-danger` over it.
    let background = hovered.then(|| {
        if look.danger {
            mix(colors.status_danger, colors.background_modifier_hover, 0.06)
        } else {
            colors.background_modifier_hover
        }
    });
    button::Style {
        background: background.map(Into::into),
        text_color: look.color(theme),
        border: border::rounded(ITEM_RADIUS),
        ..button::Style::default()
    }
}

/// CSS `color-mix(in srgb, a share, b)`.
fn mix(a: Color, b: Color, share: f32) -> Color {
    let rest = 1.0 - share;
    Color {
        r: a.r * share + b.r * rest,
        g: a.g * share + b.g * rest,
        b: a.b * share + b.b * rest,
        a: a.a * share + b.a * rest,
    }
}

/// `.contextMenu`: the rows on a bordered card, as wide as it is given. The cursor over the
/// card does not reach the backdrop under it.
fn card<'a, Message: Clone + 'a>(
    part: Part,
    rows: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let card = container(Column::with_children(rows).width(Fill))
        .width(Fill)
        // `box-sizing: border-box`: the border is inside the card, around the padding.
        .padding(CARD_INSET)
        .style(surface(part, |theme: &Theme| {
            let colors = theme.colors();
            // `--form-surface-background` is `--background-tertiary` in the dark theme.
            container::Style {
                background: Some(crate::theme::palette::form_surface(theme).into()),
                border: border::rounded(CARD_RADIUS)
                    .width(CARD_BORDER)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        }))
        .on_glass(part, CARD_RADIUS);
    mouse_area(card)
        .interaction(mouse::Interaction::Idle)
        .into()
}

/// Where a card `size` long goes along one axis of `total`: at `start`, else (when it does
/// not fit there) at `flipped`, else where it overflows least; then moved back inside
/// [`EDGE_PADDING`] of the edges (floating-ui's `flip` then `shift`).
fn place(start: f32, flipped: f32, size: f32, total: f32) -> f32 {
    let at = flip(start, flipped, size, total);
    shift(at, size, total)
}

/// How far a card `size` long at `at` runs past [`EDGE_PADDING`] of the edges of `total`.
fn overflow(at: f32, size: f32, total: f32) -> f32 {
    (EDGE_PADDING - at).max(0.0) + (at + size - (total - EDGE_PADDING)).max(0.0)
}

/// `start` when a card `size` long fits there, else `flipped` when that overflows less.
fn flip(start: f32, flipped: f32, size: f32, total: f32) -> f32 {
    let start_overflow = overflow(start, size, total);
    if start_overflow <= 0.0 || start_overflow <= overflow(flipped, size, total) {
        start
    } else {
        flipped
    }
}

/// `at` moved back inside [`EDGE_PADDING`] of the edges of `total` (the start edge wins
/// when the card is longer than the room).
fn shift(at: f32, size: f32, total: f32) -> f32 {
    at.min(total - EDGE_PADDING - size).max(EDGE_PADDING)
}

/// Which side of its row a submenu went to, decided when it opened: Base UI's submenu
/// positioner (`inline-end`, aligned at the start, `collisionAvoidance` flipping the side
/// and the alignment, with the fallback axis at the end), shifted only along the row's
/// edge, so the submenu never covers its row.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    /// Beside the row, its top at the row's top, else (`end`) its bottom at the row's
    /// bottom. Right of the row when `right`, else left.
    Beside { right: bool, end: bool },
    /// Under the row (`below`) or above it, its left edge at the row's: neither side has
    /// room, so the submenu overlaps the main card's other rows, never its own.
    Across { below: bool },
}

/// The submenu of `size` for `row` (window coordinates) of the main card `main`, in a
/// window `total` large: the side chosen and where it goes.
fn place_submenu(main: Rectangle, row: Rectangle, size: Size, total: Size) -> (Side, Point) {
    let fits = |at: Point| {
        overflow(at.x, size.width, total.width) <= 0.0
            && overflow(at.y, size.height, total.height) <= 0.0
    };
    let fits_x = |x: f32| overflow(x, size.width, total.width) <= 0.0;
    let mut sides = Vec::with_capacity(6);
    // floating-ui's order: the side, then its other alignment, then the other side.
    for right in [true, false] {
        for end in [false, true] {
            sides.push(Side::Beside { right, end });
        }
    }
    sides.extend([Side::Across { below: true }, Side::Across { below: false }]);
    let unshifted = |side: Side| submenu_at(side, main, row, size);
    // The first side that fits whole; else, beside the row on a side that has the room
    // across, shifted up or down; else the way across with more room.
    let side = sides
        .iter()
        .copied()
        .find(|side| fits(unshifted(*side)))
        .or_else(|| {
            [true, false]
                .into_iter()
                .map(|right| Side::Beside { right, end: false })
                .find(|side| fits_x(unshifted(*side).x))
        })
        .unwrap_or_else(|| {
            let below = total.height - EDGE_PADDING - (row.y + row.height);
            let above = row.y - EDGE_PADDING;
            Side::Across {
                below: below >= above,
            }
        });
    (side, shift_submenu(side, unshifted(side), row, size, total))
}

/// Where a submenu of `size` on `side` of `row` goes before it is shifted.
fn submenu_at(side: Side, main: Rectangle, row: Rectangle, size: Size) -> Point {
    match side {
        Side::Beside { right, end } => Point::new(
            if right {
                main.x + main.width - CARD_INSET + SUBMENU_OFFSET
            } else {
                main.x + CARD_INSET - SUBMENU_OFFSET - size.width
            },
            if end {
                row.y + row.height - size.height
            } else {
                row.y
            },
        ),
        Side::Across { below } => Point::new(
            row.x,
            if below {
                row.y + row.height + SUBMENU_OFFSET
            } else {
                row.y - SUBMENU_OFFSET - size.height
            },
        ),
    }
}

/// `at` moved back inside the window along the row's edge only: up or down beside the
/// row, left or right across it; across, it stays clear of the row even when that leaves
/// it past the window's edge.
fn shift_submenu(side: Side, at: Point, row: Rectangle, size: Size, total: Size) -> Point {
    match side {
        Side::Beside { .. } => Point::new(at.x, shift(at.y, size.height, total.height)),
        Side::Across { below } => {
            let y = shift(at.y, size.height, total.height);
            let y = if below {
                y.max(row.y + row.height)
            } else {
                y.min(row.y - size.height)
            };
            Point::new(shift(at.x, size.width, total.width), y)
        }
    }
}

/// Whether `point` is in the triangle `a`, `b`, `c`.
fn in_triangle(point: Point, a: Point, b: Point, c: Point) -> bool {
    let cross =
        |p: Point, q: Point, r: Point| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let (d1, d2, d3) = (cross(a, b, point), cross(b, c, point), cross(c, a, point));
    let negative = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let positive = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(negative && positive)
}

/// The open submenu: which row opened it and where that row is, from the top of the
/// main card's rows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SubmenuRow {
    index: usize,
    top: f32,
    height: f32,
}

/// The menu's cards placed in the window: the main card at the cursor, the open submenu's
/// beside its row.
struct Anchored<'a, Message> {
    /// The main card, then the open submenu's.
    cards: Vec<Element<'a, Message>>,
    /// Each card's width before the window narrows it.
    widths: Vec<f32>,
    anchor: Point,
    submenu: Option<SubmenuRow>,
}

/// What the menu remembers between frames: where its cards were placed, and where the
/// cursor left the open submenu's row.
#[derive(Debug, Default)]
struct Placed {
    /// The window and the anchor the main card was placed for, and where it went: it stays
    /// there while it is open, moved only to stay inside the window should it grow.
    main: Option<(Size, Point, Point)>,
    /// The submenu row, the main card and the window the submenu was placed for, and the
    /// side it took.
    submenu: Option<(SubmenuRow, Rectangle, Size, Side)>,
    /// Where the cursor was last over the open submenu's row: the apex of the triangle it
    /// may cross on its way into the submenu (floating-ui's `safePolygon`).
    exit: Option<Point>,
}

impl<Message> Anchored<'_, Message> {
    /// The open submenu's row in window coordinates, for the main card at `main`.
    fn row(&self, main: Rectangle) -> Option<Rectangle> {
        self.submenu.map(|row| {
            Rectangle::new(
                Point::new(main.x + CARD_INSET, main.y + CARD_INSET + row.top),
                Size::new(main.width - 2.0 * CARD_INSET, row.height),
            )
        })
    }

    /// The cursor the main card sees: none while the cursor is over the submenu or on its
    /// way there from the submenu's row (inside the triangle from where it left the row to
    /// the submenu's near edge), so the rows it crosses do not close the submenu.
    fn main_cursor(
        &self,
        placed: &Placed,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) -> mouse::Cursor {
        let mut cards = layout.children();
        let (Some(main), Some(sub)) = (cards.next(), cards.next()) else {
            return cursor;
        };
        let Some(position) = cursor.position() else {
            return cursor;
        };
        let (main, sub) = (main.bounds(), sub.bounds());
        if sub.contains(position) {
            return cursor.levitate();
        }
        let (Some(row), Some(exit)) = (self.row(main), placed.exit) else {
            return cursor;
        };
        if row.contains(position) {
            return cursor;
        }
        let (near_a, near_b) = near_edge(sub, row);
        if in_triangle(position, exit, near_a, near_b) {
            cursor.levitate()
        } else {
            cursor
        }
    }
}

/// The two corners of the submenu `sub` on the side facing `row`.
fn near_edge(sub: Rectangle, row: Rectangle) -> (Point, Point) {
    let (left, right) = (sub.x, sub.x + sub.width);
    let (top, bottom) = (sub.y, sub.y + sub.height);
    if left >= row.x + row.width {
        (Point::new(left, top), Point::new(left, bottom))
    } else if right <= row.x {
        (Point::new(right, top), Point::new(right, bottom))
    } else if top >= row.y + row.height {
        (Point::new(left, top), Point::new(right, top))
    } else {
        (Point::new(left, bottom), Point::new(right, bottom))
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Anchored<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Placed>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Placed::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.cards.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.cards);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let bounds = limits.width(Fill).height(Fill).max();
        // `max-width: min(…, 100vw - 1.5rem)`, and `min-width: min(13rem, 100vw - 1.5rem)`.
        let room = (bounds.width - 2.0 * EDGE_PADDING).max(0.0);
        let mut nodes = self
            .cards
            .iter_mut()
            .zip(&mut tree.children)
            .zip(&self.widths)
            .map(|((card, tree), width)| {
                let width = width.min(room);
                card.as_widget_mut().layout(
                    tree,
                    renderer,
                    &layout::Limits::new(Size::new(width, 0.0), Size::new(width, bounds.height)),
                )
            })
            .collect::<Vec<_>>()
            .into_iter();
        let placed = tree.state.downcast_mut::<Placed>();
        let mut children = Vec::with_capacity(2);
        let Some(main_node) = nodes.next() else {
            return layout::Node::new(bounds);
        };
        // The main card goes where it was placed when the menu opened (or the window last
        // changed size): nothing the cursor does moves it.
        let size = main_node.size();
        let position = match placed.main {
            Some((window, anchor, at)) if window == bounds && anchor == self.anchor => Point::new(
                shift(at.x, size.width, bounds.width),
                shift(at.y, size.height, bounds.height),
            ),
            _ => {
                let at = Point::new(
                    place(self.anchor.x, self.anchor.x, size.width, bounds.width),
                    place(
                        self.anchor.y + CURSOR_OFFSET,
                        self.anchor.y - CURSOR_OFFSET - size.height,
                        size.height,
                        bounds.height,
                    ),
                );
                placed.main = Some((bounds, self.anchor, at));
                at
            }
        };
        let main = Rectangle::new(position, size);
        children.push(main_node.move_to(position));
        match (nodes.next(), self.submenu) {
            (Some(node), Some(submenu)) => {
                let size = node.size();
                let row = self.row(main).unwrap_or(main);
                // The submenu keeps the side it took when it opened.
                let position = match placed.submenu {
                    Some((was, card, window, side))
                        if was == submenu && card == main && window == bounds =>
                    {
                        let at = submenu_at(side, main, row, size);
                        shift_submenu(side, at, row, size, bounds)
                    }
                    _ => {
                        let (side, at) = place_submenu(main, row, size, bounds);
                        placed.submenu = Some((submenu, main, bounds, side));
                        at
                    }
                };
                children.push(node.move_to(position));
            }
            _ => placed.submenu = None,
        }
        layout::Node::with_children(bounds, children)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let id = iced::widget::Id::new(CARD_ID);
        for ((card, tree), layout) in self
            .cards
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            operation.container(Some(&id), layout.bounds());
            card.as_widget_mut()
                .operate(tree, layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let main_cursor = {
            let placed = tree.state.downcast_ref::<Placed>();
            self.main_cursor(placed, layout, cursor)
        };
        // Where the cursor leaves the open submenu's row from: the apex of the way into the
        // submenu. Gone once the cursor is in the submenu or has strayed off the way.
        let main = layout.children().next().map(|card| card.bounds());
        let row = main.and_then(|main| self.row(main));
        let placed = tree.state.downcast_mut::<Placed>();
        if layout.children().nth(1).is_none() {
            placed.exit = None;
        } else if let (Some(position), Some(row)) = (cursor.position(), row) {
            if row.contains(position) {
                placed.exit = Some(position);
            } else if !main_cursor.is_levitating() {
                placed.exit = None;
            }
        }
        for (index, ((card, tree), layout)) in self
            .cards
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .enumerate()
        {
            let cursor = if index == 0 { main_cursor } else { cursor };
            card.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let main_cursor = self.main_cursor(tree.state.downcast_ref(), layout, cursor);
        self.cards
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .enumerate()
            .map(|(index, ((card, tree), layout))| {
                let cursor = if index == 0 { main_cursor } else { cursor };
                card.as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or(mouse::Interaction::None)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let main_cursor = self.main_cursor(tree.state.downcast_ref(), layout, cursor);
        for (index, ((card, tree), layout)) in self
            .cards
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .enumerate()
        {
            let cursor = if index == 0 { main_cursor } else { cursor };
            card.as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        overlay::from_children(
            &mut self.cards,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<Anchored<'a, Message>> for Element<'a, Message> {
    fn from(anchored: Anchored<'a, Message>) -> Self {
        IcedElement::new(anchored)
    }
}
