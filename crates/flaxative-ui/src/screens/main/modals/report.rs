//! The report flow modal (Daily use spec §3.12; `fork:fluxer_app/src/features/moderation/components/report_flow/`
//! `ReportFlowModal.{tsx,module.css}`, `ReportFlowScreenView`, `ReportFlowOptionList`,
//! `ReportFlowChecklist`, `ReportFlowBanner`, `ReportFlowSummary`, `ReportFlowThankYou`,
//! `ReportFlowNotice`, `ReportFlowPreview`): a small modal drawing whatever screens the
//! server sends.
//!
//! - The header: the screen's title and subtitle ("Check your report" / "Make sure this
//!   looks right before you send it." on the summary, "Report sent" or "Thanks for flagging
//!   this" at the end) and the close X.
//! - A screen: on the first one the reported message (drawn as in the list, in a bordered
//!   box at most 13.75 rem high), the urgent banner ("If someone is in immediate danger, …")
//!   on an urgent screen, then either its checklist (a box and the label with its
//!   description per item) or its options heading and options (a bordered list of rows
//!   with a caret, or the external-link icon for a `link` outcome).
//! - The summary: the good-faith statement (with the "community guidelines" link when the
//!   instance has one), "Message you're reporting" with the message, "Your answers" as the
//!   original's timeline list, the reason a send failed.
//! - A notice: its body; the thank-you screen: its body and, when the author can be
//!   blocked, "Your options" with "Block {name}", "Hides their messages and stops them
//!   messaging you" and the red Block ("Blocked", disabled, once they are).
//! - The footer, stretched as `Modal.Footer stretchButtons`: Back (when there is one to go
//!   to) on a choice screen; Next, beside Back, on a checklist (enabled at `min_checked`)
//!   or an info screen; Back and the red "Send report" (or "Done" after a final refusal) on
//!   the summary; "Done" at the end; "Try again" after a failed load.
//!
//! Everything is the store's (`flaxative_core::report`): [`model`] is its
//! [`ReportModalModel`], [`update`] turns what was clicked into `UserAction::Report`. A
//! one-off note of the store (`flash`, "The report form changed. Please start again.") is
//! drawn at the top of the card, where the original shows it as a toast. The original's
//! slide between steps (`SteppedCarousel`) is not drawn.

use flaxative_core::report::{
    self, BlockOffer, ReportBody, ReportItemView, ReportModalModel, ReportOptionView,
};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, ReportAction, UserAction};
use iced::widget::text::{LineHeight, Span};
use iced::widget::{
    Column, Space, button, checkbox, column, container, mouse_area, row, scrollable, space, span,
    svg, text,
};
use iced::{Alignment, Center, Fill, Length, Padding, Pixels, border};

use crate::Element;
use crate::theme::fonts::{FONT_SANS, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::{button as buttons, modal};

/// `.root.small { width: 27.5rem }`.
pub const WIDTH: f32 = modal::SMALL;
/// `.messageScroller { max-height: min(13.75rem, 40vh) }`.
pub const PREVIEW_MAX_HEIGHT: f32 = 220.0;
/// The card is kept inside the window; its body scrolls.
const BODY_MAX_HEIGHT: f32 = 480.0;
/// `.layout { padding: 1rem }`.
const PADDING: f32 = 16.0;
/// `.container { gap: 1rem }`, `.section { gap: 0.5rem }`.
const GAP: f32 = 16.0;
const SECTION_GAP: f32 = 8.0;
/// `.subtitle { font-size: 0.9375rem; line-height: 1.375rem }`; the body texts too.
const BODY_SIZE: f32 = 15.0;
const BODY_LINE: f32 = 22.0;
/// `.heading`, `.disclaimer`, the banner: 0.875rem / 1.25rem.
const SMALL_SIZE: f32 = 14.0;
const SMALL_LINE: f32 = 20.0;
/// `.label { font-size: 1rem; line-height: 1.25rem }` of options and checklist items.
const LABEL_SIZE: f32 = 16.0;
const LABEL_LINE: f32 = 20.0;
/// `.row { min-height: 3.25rem; padding: 0.875rem 0.875rem 0.875rem 1rem; gap: 0.75rem }`:
/// a one-line row is 3.25 rem high, its 1.25 rem label centred, so 1 rem above and below.
const OPTION_PADDING: Padding = Padding {
    top: 16.0,
    right: 14.0,
    bottom: 16.0,
    left: 16.0,
};
/// The caret and the external-link icon: 18 px.
const OPTION_ICON: f32 = 18.0;
/// `ReportFlowBanner`'s info icon: 20 px.
const BANNER_ICON: f32 = 20.0;
/// The timeline's dot: 0.375rem, 0.5rem from the top of a 1.25rem line.
const DOT: f32 = 6.0;

/// What was clicked in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// An option row.
    Choose(String),
    /// A checklist item.
    Toggle(String),
    Next,
    Back,
    /// "Send report".
    Submit,
    /// The summary's "community guidelines".
    Guidelines,
    /// "Block" on the thank-you screen.
    Block,
    /// "Try again" after a failed load.
    Retry,
    /// The X, Escape, the backdrop, "Done".
    Close,
    /// Something in the message preview, which does nothing.
    Preview,
}

/// The modal; `None` while no report is open.
#[must_use]
pub fn model(app: &App) -> Option<ReportModalModel> {
    report::report_modal(app)
}

/// The reported message (channel, message), for the preview.
#[must_use]
pub fn target(app: &App) -> Option<(fluxer_proto::Snowflake, fluxer_proto::Snowflake)> {
    app.report
        .as_ref()
        .map(|state| (state.channel_id, state.message_id))
}

/// Whether the body shows the reported message.
#[must_use]
pub fn shows_preview(model: &ReportModalModel) -> bool {
    matches!(
        model.body,
        ReportBody::Screen { preview: true, .. } | ReportBody::Summary { .. }
    )
}

/// What the store is told.
#[must_use]
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    let action = match message {
        Message::Choose(option) => ReportAction::Choose(option),
        Message::Toggle(item) => ReportAction::ToggleItem(item),
        Message::Next => ReportAction::Next,
        Message::Back => ReportAction::Back,
        Message::Submit => ReportAction::Submit,
        Message::Guidelines => ReportAction::OpenLink,
        Message::Close => ReportAction::Close,
        // Only while the author is offered and not blocked yet.
        Message::Block => match report::block_action(app) {
            Some(_) => ReportAction::BlockAuthor,
            None => return Vec::new(),
        },
        // The same message again: the store fetches the flow once more.
        Message::Retry => match target(app) {
            Some((channel_id, message_id)) => ReportAction::Open {
                channel_id,
                message_id,
            },
            None => return Vec::new(),
        },
        Message::Preview => return Vec::new(),
    };
    vec![UserAction::Report(action)]
}

/// `base` with the modal over it; `preview` is the reported message drawn as in the list.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &ReportModalModel,
    preview: Option<Element<'a, Message>>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, view(model, preview).map(wrap), close)
}

/// The card.
pub fn view<'a>(
    model: &ReportModalModel,
    preview: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut header = Column::new().spacing(SECTION_GAP).push(
        row![
            text(model.title.clone())
                .size(18)
                .line_height(LineHeight::Absolute(Pixels(20.0)))
                .font(FONT_SANS_SEMIBOLD)
                .style(palette::text::default)
                .width(Fill),
            close_button(),
        ]
        .spacing(8)
        .align_y(Center),
    );
    if let Some(subtitle) = &model.subtitle {
        header = header.push(secondary_text(subtitle.clone(), BODY_SIZE, BODY_LINE));
    }
    let mut content = Column::new().spacing(GAP);
    if let Some(flash) = &model.flash {
        content = content.push(banner(flash.clone()));
    }
    content = content.push(body(model, preview));
    let body = scrollable(container(content).width(Fill).padding(Padding {
        top: 4.0,
        right: PADDING,
        bottom: PADDING,
        left: PADDING,
    }))
    .height(Length::Shrink);
    let mut card = column![
        container(header).padding(PADDING).width(Fill),
        container(body).max_height(BODY_MAX_HEIGHT),
    ];
    if let Some(footer) = footer(model) {
        card = card.push(footer);
    }
    container(card)
        .width(WIDTH)
        .style(modal::card_style)
        .on_glass(Part::Modal, modal::RADIUS)
}

fn body<'a>(
    model: &ReportModalModel,
    preview: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    match &model.body {
        ReportBody::Loading => container(spinner())
            .width(Fill)
            .height(128)
            .center(Fill)
            .into(),
        ReportBody::LoadFailed { text: note } => {
            container(secondary_text((*note).to_owned(), BODY_SIZE, BODY_LINE).align_x(Center))
                .width(Fill)
                .padding([16, 0])
                .center_x(Fill)
                .into()
        }
        ReportBody::Screen {
            preview: with_preview,
            options_heading,
            options,
            checklist,
        } => {
            let mut column = Column::new().spacing(GAP);
            if *with_preview && let Some(preview) = preview {
                column = column.push(preview_box(preview));
            }
            if let Some(urgent) = model.urgent_banner {
                column = column.push(banner(urgent.to_owned()));
            }
            if let Some(items) = checklist {
                column = column.push(checklist_view(items));
            } else if !options.is_empty() {
                let mut section = Column::new().spacing(SECTION_GAP);
                if let Some(heading) = options_heading {
                    section = section.push(heading_text(heading.clone()));
                }
                column = column.push(section.push(option_list(options)));
            }
            column.into()
        }
        ReportBody::Summary {
            disclaimer,
            guidelines,
            preview_heading,
            answers_heading,
            answers,
        } => {
            let mut column = Column::new().spacing(GAP);
            if let Some(urgent) = model.urgent_banner {
                column = column.push(banner(urgent.to_owned()));
            }
            column = column.push(disclaimer_text(disclaimer, guidelines.is_some()));
            if let Some(preview) = preview {
                column = column.push(
                    column![
                        heading_text((*preview_heading).to_owned()),
                        preview_box(preview)
                    ]
                    .spacing(SECTION_GAP),
                );
            }
            column = column.push(
                column![
                    heading_text((*answers_heading).to_owned()),
                    timeline(answers)
                ]
                .spacing(SECTION_GAP),
            );
            if let Some(note) = &model.submit_note {
                column = column.push(submit_note(note.clone()));
            }
            column.into()
        }
        ReportBody::Notice { body, .. } => {
            secondary_text(body.clone(), BODY_SIZE, BODY_LINE).into()
        }
        ReportBody::Thanks { body, block } => {
            let mut column =
                Column::new()
                    .spacing(GAP)
                    .push(secondary_text(body.clone(), BODY_SIZE, BODY_LINE));
            if let Some(offer) = block {
                column = column.push(block_offer(offer));
            }
            column.into()
        }
    }
}

/// The footer; `None` on a choice screen without Back and while loading.
fn footer<'a>(model: &ReportModalModel) -> Option<Element<'a, Message>> {
    let mut buttons: Vec<Element<'a, Message>> = Vec::new();
    if let Some(retry) = model.retry_label {
        buttons.push(stretched(buttons::primary(retry).on_press(Message::Retry)));
    } else {
        if model.back {
            let back = buttons::secondary(report::BACK);
            buttons.push(stretched(if model.submitting {
                back
            } else {
                back.on_press(Message::Back)
            }));
        }
        if let Some(enabled) = model.next {
            let next = buttons::primary(report::NEXT);
            buttons.push(stretched(if enabled {
                next.on_press(Message::Next)
            } else {
                next
            }));
        }
        if let Some(submit) = model.submit_label {
            let send = buttons::secondary(submit).style(palette::button::danger);
            buttons.push(stretched(if model.submitting {
                send
            } else {
                send.on_press(Message::Submit)
            }));
        }
        if let Some(done) = model.done_label {
            buttons.push(stretched(buttons::primary(done).on_press(Message::Close)));
        }
    }
    (!buttons.is_empty()).then(|| {
        container(iced::widget::Row::with_children(buttons).spacing(8))
            .width(Fill)
            .padding(PADDING)
            .into()
    })
}

/// A footer button as `.splitFooter > * { flex: 1 1 0 }`.
fn stretched<'a>(button: iced::widget::Button<'a, Message, Theme>) -> Element<'a, Message> {
    button.width(Fill).into()
}

/// `ReportFlowOptionList`: one bordered box of rows.
fn option_list<'a>(options: &[ReportOptionView]) -> Element<'a, Message> {
    let count = options.len();
    let mut list = Column::new();
    for (index, option) in options.iter().enumerate() {
        let icon = if option.link {
            IconName::ArrowSquareOutBold
        } else {
            IconName::CaretRight
        };
        let row = button(
            row![
                text(option.label.clone())
                    .size(LABEL_SIZE)
                    .line_height(LineHeight::Absolute(Pixels(LABEL_LINE)))
                    .font(FONT_SANS)
                    .width(Fill),
                svg(icons::svg(icon))
                    .width(OPTION_ICON)
                    .height(OPTION_ICON)
                    .style(|theme: &Theme, _| svg::Style {
                        color: Some(theme.colors().text_primary_muted),
                    }),
            ]
            .spacing(12)
            .align_y(Center),
        )
        .width(Fill)
        .height(Length::Shrink)
        .padding(OPTION_PADDING)
        .style(option_style)
        .on_press(Message::Choose(option.id.clone()));
        list = list.push(container(row).width(Fill).height(Length::Shrink));
        if index + 1 < count {
            list = list.push(rule());
        }
    }
    container(list.width(Fill))
        .width(Fill)
        .style(box_style(12.0))
        .clip(true)
        .into()
}

fn option_style(
    theme: &Theme,
    status: iced::widget::button::Status,
) -> iced::widget::button::Style {
    use iced::widget::button::Status;
    let colors = theme.colors();
    iced::widget::button::Style {
        background: match status {
            Status::Hovered => Some(colors.background_modifier_hover.into()),
            Status::Pressed => Some(colors.background_modifier_selected.into()),
            Status::Active | Status::Disabled => None,
        },
        text_color: colors.text_primary,
        ..iced::widget::button::Style::default()
    }
}

/// The 1 px line between option rows.
fn rule<'a>() -> Element<'a, Message> {
    container(space().width(Fill).height(1))
        .width(Fill)
        .height(1)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_header_secondary.into()),
            ..container::Style::default()
        })
        .into()
}

/// `ReportFlowChecklist`: a 20 px box beside each label and its description; a click
/// anywhere on the row ticks it.
fn checklist_view<'a>(items: &[ReportItemView]) -> Element<'a, Message> {
    let mut list = Column::new().spacing(8);
    for item in items {
        let mut label = Column::new().spacing(2).width(Fill).push(
            text(item.label.clone())
                .size(LABEL_SIZE)
                .line_height(LineHeight::Absolute(Pixels(LABEL_LINE))),
        );
        if let Some(description) = &item.description {
            label = label.push(secondary_text(description.clone(), SMALL_SIZE, 18.0));
        }
        let id = item.id.clone();
        let row = row![
            checkbox(item.checked)
                .size(20)
                .style(palette::checkbox::default)
                .on_toggle(move |_| Message::Toggle(id.clone())),
            label,
        ]
        .spacing(12)
        .align_y(Alignment::Start);
        list = list.push(
            mouse_area(container(row).width(Fill).padding([4, 0]))
                .on_press(Message::Toggle(item.id.clone()))
                .interaction(iced::mouse::Interaction::Pointer),
        );
    }
    list.into()
}

/// `ReportFlowBanner`: the info icon and the text on the note colour.
fn banner<'a>(note: String) -> Element<'a, Message> {
    container(
        row![
            svg(icons::svg(IconName::Info))
                .width(BANNER_ICON)
                .height(BANNER_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().alert_note_color),
                }),
            text(note)
                .size(SMALL_SIZE)
                .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
                .style(palette::text::default)
                .width(Fill),
        ]
        .spacing(10)
        .align_y(Alignment::Start),
    )
    .width(Fill)
    .padding([12, 14])
    .style(|theme: &Theme| {
        let note = theme.colors().alert_note_color;
        container::Style {
            background: Some(note.scale_alpha(0.1).into()),
            border: border::rounded(8).width(1).color(note.scale_alpha(0.5)),
            ..container::Style::default()
        }
    })
    .into()
}

/// The summary's good-faith statement, with the guidelines link when there is one.
fn disclaimer_text<'a>(disclaimer: &'static str, link: bool) -> Element<'a, Message> {
    let mut spans: Vec<Span<'a, Message>> = vec![span(disclaimer)];
    if link {
        spans.push(span(" "));
        spans.push(
            span(report::GUIDELINES_LINK)
                .link(Message::Guidelines)
                .underline(true),
        );
        spans.push(span("."));
    }
    let rich: iced::widget::text::Rich<'a, Message, Message, Theme> =
        iced::widget::rich_text(spans)
            .on_link_click(std::convert::identity)
            .size(SMALL_SIZE)
            .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_secondary),
            });
    rich.into()
}

/// `TimelineList ordered`: a brand dot before each answer, joined by a line.
fn timeline<'a>(answers: &[String]) -> Element<'a, Message> {
    let count = answers.len();
    let mut list = Column::new();
    for (index, answer) in answers.iter().enumerate() {
        let mut marker = column![
            Space::new().height(7),
            container(space().width(DOT).height(DOT))
                .width(DOT)
                .height(DOT)
                .style(|theme: &Theme| container::Style {
                    background: Some(crate::theme::palette::timeline_dot(theme).into()),
                    border: border::rounded(DOT / 2.0),
                    ..container::Style::default()
                }),
        ]
        .width(10)
        .align_x(Center);
        let last = index + 1 == count;
        if !last {
            marker = marker.push(
                container(space().width(2).height(Fill))
                    .width(2)
                    .height(Fill)
                    .style(|theme: &Theme| container::Style {
                        background: Some(theme.colors().background_header_secondary.into()),
                        border: border::rounded(1),
                        ..container::Style::default()
                    }),
            );
        }
        let entry = text(answer.clone())
            .size(SMALL_SIZE)
            .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
            .style(palette::text::default)
            .width(Fill);
        let entry = container(entry).padding(Padding {
            bottom: if last { 0.0 } else { 8.0 },
            ..Padding::ZERO
        });
        list = list.push(row![marker, entry].spacing(6).height(Length::Shrink));
    }
    list.into()
}

/// `.submitNote`: the reason on the danger colour at 12 %.
fn submit_note<'a>(note: String) -> Element<'a, Message> {
    container(
        text(note)
            .size(SMALL_SIZE)
            .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
            .style(palette::text::default),
    )
    .width(Fill)
    .padding([10, 14])
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().status_danger.scale_alpha(0.12).into()),
        border: border::rounded(8),
        ..container::Style::default()
    })
    .into()
}

/// "Your options" with "Block {name}".
fn block_offer<'a>(offer: &BlockOffer) -> Element<'a, Message> {
    let button = if offer.blocked {
        buttons::secondary(offer.button).width(Length::Shrink)
    } else {
        buttons::secondary(offer.button)
            .width(Length::Shrink)
            .style(palette::button::danger)
            .on_press(Message::Block)
    };
    let row = row![
        column![
            text(offer.title.clone())
                .size(BODY_SIZE)
                .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
                .font(FONT_SANS_SEMIBOLD)
                .style(palette::text::default),
            text(offer.description)
                .size(13)
                .line_height(LineHeight::Absolute(Pixels(18.0)))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        ]
        .spacing(2)
        .width(Fill),
        button,
    ]
    .spacing(16)
    .align_y(Center);
    column![
        heading_text(offer.heading.to_owned()),
        container(row)
            .width(Fill)
            .padding([14, 16])
            .style(box_style(12.0)),
    ]
    .spacing(SECTION_GAP)
    .into()
}

/// The message in its bordered box, at most [`PREVIEW_MAX_HEIGHT`] high.
fn preview_box<'a>(preview: Element<'a, Message>) -> Element<'a, Message> {
    container(
        container(preview)
            .max_height(PREVIEW_MAX_HEIGHT - 16.0)
            .clip(true),
    )
    .width(Fill)
    .padding([8, 0])
    .style(box_style(8.0))
    .into()
}

/// A `--background-secondary-alt` box with a `--background-header-secondary` border.
fn box_style(radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary_alt.into()),
            border: border::rounded(radius)
                .width(1)
                .color(colors.background_header_secondary),
            ..container::Style::default()
        }
    }
}

/// `.heading`: 0.875rem semibold, `--text-primary`.
fn heading_text<'a>(label: String) -> Element<'a, Message> {
    text(label)
        .size(SMALL_SIZE)
        .line_height(LineHeight::Absolute(Pixels(SMALL_LINE)))
        .font(FONT_SANS_SEMIBOLD)
        .style(palette::text::default)
        .into()
}

/// A `--text-secondary` text.
fn secondary_text<'a>(content: String, size: f32, line: f32) -> iced::widget::Text<'a, Theme> {
    text(content)
        .size(size)
        .line_height(LineHeight::Absolute(Pixels(line)))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_secondary),
        })
}

/// `Spinner`: three dots of `--text-secondary` at 30 %, drawn still.
fn spinner<'a>() -> Element<'a, Message> {
    let dot = || {
        container(space())
            .width(8)
            .height(8)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().text_secondary.scale_alpha(0.3).into()),
                border: border::rounded(4),
                ..container::Style::default()
            })
    };
    row![dot(), dot(), dot()].spacing(2).into()
}

/// The header's X.
fn close_button<'a>() -> Element<'a, Message> {
    button(
        svg(icons::svg(IconName::X))
            .width(24)
            .height(24)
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
    .width(32)
    .height(32)
    .padding(4)
    .style(|theme: &Theme, status| iced::widget::button::Style {
        background: matches!(
            status,
            iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed
        )
        .then(|| theme.colors().background_modifier_hover.into()),
        border: border::rounded(4),
        ..iced::widget::button::Style::default()
    })
    .on_press(Message::Close)
    .into()
}
