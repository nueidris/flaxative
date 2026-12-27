//! The web app's modal (`fork:fluxer_app/src/features/app/components/dialogs/Modal.{tsx,module.css}`
//! and `ConfirmModal.tsx`): a card in the middle of the window over a dimmed backdrop. A
//! click on the backdrop and Escape close it.
//!
//! [`over`] puts any card over a screen; [`card`] draws the standard one: a header with the
//! title and the close X, the content, and a footer of buttons on the right. The upload
//! modals (Text chat 26) and the confirm modals of the message actions use it.

use flaxative_core::theme_css::{Part, States};
use iced::widget::text::LineHeight;
use iced::widget::{Row, button, column, container, mouse_area, opaque, row, space, stack, svg};
use iced::{Center, Color, Fill, Padding, Pixels, Shadow, Vector, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{palette, skin};
use crate::widgets::glass::OnGlass as _;

/// `.root.small { width: 27.5rem }`.
pub const SMALL: f32 = 440.0;
/// `.root.small:has(.footer) { min-height: 12.5rem }`.
pub const SMALL_MIN_HEIGHT: f32 = 200.0;
/// `.root { border-radius: 0.5rem }`.
pub const RADIUS: f32 = 8.0;
/// `.layout { padding: 1rem }`; `.content { padding: 0 1rem 1rem }`.
const PADDING: f32 = 16.0;
/// The content's side padding (`.content { padding: 0 1rem }`), for a body sized to the card.
pub const CONTENT_PADDING: f32 = PADDING;
/// `.headerText h3 { font-size: 1.125rem; line-height: 1.25rem }`.
const TITLE_SIZE: f32 = 18.0;
const TITLE_LINE: f32 = 20.0;
/// `.headerInner button { width: 2rem; height: 2rem; padding: 0.25rem }`.
const CLOSE_SIZE: f32 = 32.0;
const CLOSE_ICON: f32 = 24.0;
/// `.layout.footer { gap: 0.5rem }`.
const FOOTER_GAP: f32 = 8.0;
/// `.description { font-size: 0.875rem; line-height: 1.4 }`, `--text-primary-muted`.
pub const DESCRIPTION_SIZE: f32 = 14.0;
pub const DESCRIPTION_LINE: f32 = 19.6;

/// `base` with `card` in the middle of a backdrop; a click on the backdrop and Escape
/// publish `close`.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    card: Element<'a, M>,
    close: M,
) -> Element<'a, M> {
    let layer = stack![
        opaque(
            mouse_area(container(space().width(Fill).height(Fill)).style(backdrop_style))
                .on_press(close.clone())
        ),
        container(opaque(card)).center(Fill),
    ];
    stack![
        // Nothing of the screen under the modal floats over it (#646, #660).
        crate::widgets::covered::covered(base),
        crate::screens::main::screenshare::picker::on_escape(layer.into(), Some(close))
    ]
    .into()
}

/// The centered settings card and the full window's scrim. The settings window handles
/// Escape itself (search and nested dialogs take precedence).
pub fn settings_layer<'a, M: Clone + 'a>(card: Element<'a, M>, close: M) -> Element<'a, M> {
    stack![
        opaque(
            mouse_area(container(space().width(Fill).height(Fill)).style(settings_backdrop_style))
                .on_press(close)
        ),
        container(opaque(card)).center(Fill),
    ]
    .into()
}

/// The standard card, `width` wide: `title` with the close X (when `close` is given) over
/// `content`, and `footer` (buttons, right-aligned) under it.
pub fn card<'a, M: Clone + 'a>(
    title: &str,
    close: Option<M>,
    content: Element<'a, M>,
    footer: Vec<Element<'a, M>>,
    width: f32,
) -> Element<'a, M> {
    let footer = (!footer.is_empty()).then(|| {
        container(Row::with_children(footer).spacing(FOOTER_GAP))
            .width(Fill)
            .align_right(Fill)
            .padding(PADDING)
    });
    layout(
        header(title, close),
        content,
        footer.map(Element::from),
        width,
    )
}

/// The standard card with `Modal.Footer stretchButtons`
/// (`.layout.footer.stretchButtons { flex-direction: column; align-items: stretch }`):
/// `buttons` one under the other, each as wide as the card, the first on top.
pub fn card_stacked<'a, M: Clone + 'a>(
    title: &str,
    close: Option<M>,
    content: Element<'a, M>,
    buttons: Vec<iced::widget::Button<'a, M, Theme>>,
    width: f32,
) -> Element<'a, M> {
    let footer = (!buttons.is_empty()).then(|| {
        container(
            iced::widget::Column::with_children(
                buttons.into_iter().map(|button| button.width(Fill).into()),
            )
            .spacing(FOOTER_GAP),
        )
        .width(Fill)
        .padding(PADDING)
        .into()
    });
    layout(header(title, close), content, footer, width)
}

/// The header: `title` and, when `close` is given, the X.
fn header<'a, M: Clone + 'a>(title: &str, close: Option<M>) -> Element<'a, M> {
    let title = iced::widget::text(title.to_owned())
        .size(TITLE_SIZE)
        .line_height(LineHeight::Absolute(Pixels(TITLE_LINE)))
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(theme.colors().text_primary),
        })
        .width(Fill);
    let mut header = row![title].align_y(Center);
    if let Some(close) = close {
        header = header.push(close_button(close));
    }
    header.into()
}

/// The card around a header, its content and its footer.
fn layout<'a, M: 'a>(
    header: Element<'a, M>,
    content: Element<'a, M>,
    footer: Option<Element<'a, M>>,
    width: f32,
) -> Element<'a, M> {
    let body = column![
        container(header).padding(PADDING).width(Fill),
        container(content).width(Fill).padding(Padding {
            top: 0.0,
            right: PADDING,
            bottom: PADDING,
            left: PADDING,
        }),
    ]
    .push(footer);
    container(body)
        .width(width)
        .style(card_style)
        .on_glass(Part::Modal, RADIUS)
}

/// `Modal.Description`: the text of a confirm or error modal.
pub fn description<'a, M: 'a>(content: String) -> Element<'a, M> {
    iced::widget::text(content)
        .size(DESCRIPTION_SIZE)
        .line_height(LineHeight::Absolute(Pixels(DESCRIPTION_LINE)))
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(theme.colors().text_primary_muted),
        })
        .into()
}

/// The dimmed backdrop, as large as the window:
/// `.backdropCentered { background: rgba(0, 0, 0, 0.35) }` (its blur is left out).
pub fn backdrop_style(theme: &Theme) -> container::Style {
    dimmed(theme, palette::BACKDROP)
}

/// The backdrop of a dialog as large as the settings: `.backdrop { background: black }` at
/// the opacity of `ModalMotion.ts` (0.85).
pub fn settings_backdrop_style(theme: &Theme) -> container::Style {
    dimmed(theme, palette::scrim(0.85))
}

/// The window under a veil of `color`, or what the theme draws there.
fn dimmed(theme: &Theme, color: Color) -> container::Style {
    let native = container::Style {
        background: Some(color.into()),
        ..container::Style::default()
    };
    let mut style = skin::dressed(theme, Part::ModalBackdrop, States::NONE, native);
    if let Some(skin) = theme.skin()
        && let Some(opacity) = skin.style(Part::ModalBackdrop, States::NONE).opacity
    {
        style.background = style
            .background
            .map(|background| background.scale_alpha(opacity));
        style.border.color = style.border.color.scale_alpha(opacity);
    }
    style
}

/// `.root`: `--background-secondary`, a `--background-header-secondary` border, the
/// shadow.
pub fn card_style(theme: &Theme) -> container::Style {
    skin::dressed(
        theme,
        Part::Modal,
        States::NONE,
        native_card_style(theme, RADIUS),
    )
}

/// [`card_style`] without a CSS theme, with corners of `radius`.
pub(crate) fn native_card_style(theme: &Theme, radius: f32) -> container::Style {
    let colors = theme.colors();
    container::Style {
        background: Some(colors.background_secondary.into()),
        border: border::rounded(radius)
            .width(1.0)
            .color(colors.background_header_secondary),
        shadow: Shadow {
            color: palette::shadow(0.25),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        },
        text_color: Some(colors.text_primary),
        ..container::Style::default()
    }
}

/// The header's X: `--text-primary-muted` at half opacity, `--text-primary` on a
/// `--background-modifier-hover` when hovered.
fn close_button<'a, M: Clone + 'a>(close: M) -> Element<'a, M> {
    button(
        svg(icons::svg(IconName::X))
            .width(CLOSE_ICON)
            .height(CLOSE_ICON)
            .style(|theme: &Theme, status| {
                let colors = theme.colors();
                svg::Style {
                    color: Some(match status {
                        svg::Status::Hovered => colors.text_primary,
                        svg::Status::Idle => colors.text_primary_muted.scale_alpha(0.5),
                    }),
                }
            }),
    )
    .width(CLOSE_SIZE)
    .height(CLOSE_SIZE)
    .padding(4.0)
    .style(|theme: &Theme, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then(|| theme.colors().background_modifier_hover.into()),
        border: border::rounded(4.0),
        ..button::Style::default()
    })
    .on_press(close)
    .into()
}
