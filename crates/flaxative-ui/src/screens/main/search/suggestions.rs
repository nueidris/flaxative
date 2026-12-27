//! The search bar's popout (`message_search_bar/{HistorySection,PlaintextSection,
//! UsersSection,ChannelsSection,DateSection,ValuesSection}.tsx`, `MessageSearchBar.module.css`
//! `.popoutContainer`): the store's suggestion sections for the word before the cursor, each
//! under its uppercase header; a row puts its text in place of that word.

use flaxative_core::App;
use flaxative_core::chat::search::{Suggestion, SuggestionKind};
use flaxative_core::selectors::search_suggestions;
use flaxative_core::theme_css::Part;
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, container, row, scrollable, space, svg, text};
use iced::{Border, Center, Fill, Padding, Pixels};

use super::Message;
use crate::Element;
use crate::screens::main::status_popout::ellipsize_in;
use crate::theme::fonts::{FONT_SANS, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::theme::{Theme, palette};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::inline_flow::measure_text;

/// The popout's width: the bar's (`--message-search-bar-width`, 15.25 rem), at least 380 px
/// (`MessageSearchBar.tsx:226-235`, the `size` middleware: `max(reference width, 380)`, at
/// most `min(innerWidth - 32, 480)`, which the client's smallest window leaves at 380).
pub const WIDTH: f32 = 380.0;
/// What a row has for its label and hint: the popout inside its 1 px border, the list's
/// 4 px padding and the row's 8 px (`.list { padding: var(--spacing-1) }`,
/// `.option { padding: 0.1875rem var(--spacing-2) }`).
const ROW_ROOM: f32 = WIDTH - 2.0 * (1.0 + 4.0 + 8.0);
/// `.option { gap: var(--spacing-2) }`, between the label and the hint.
const ROW_GAP: f32 = 8.0;
/// `.searchFilter { padding: 0.1875rem 0.5rem }`.
const CHIP_PADDING: f32 = 8.0;
/// The popout's height before it scrolls.
const MAX_HEIGHT: f32 = 480.0;
/// `.optionTitle`: 0.9375 rem medium on 1.25 rem.
const OPTION_SIZE: f32 = 15.0;
/// `.optionDescription`: 0.8125 rem.
const DETAIL_SIZE: f32 = 13.0;
/// `.popoutSectionHeader`: 0.75 rem semibold, uppercase.
const HEADER_SIZE: f32 = 12.0;
/// `CLEAR_DESCRIPTOR`: the recent searches' "Clear" (#395).
pub const CLEAR: &str = "Clear";
/// Its trash icon (`size={remFromPx(10)}`).
const CLEAR_ICON: f32 = 10.0;

/// One section of the popout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionModel {
    pub kind: SuggestionKind,
    /// The section's header as the original writes it (shown uppercase).
    pub title: &'static str,
    pub items: Vec<Suggestion>,
}

/// The header of a section.
#[must_use]
pub fn title(kind: SuggestionKind) -> &'static str {
    match kind {
        SuggestionKind::Filters => "Search filters",
        SuggestionKind::Recent => "Recent searches",
        SuggestionKind::Users => "Users",
        SuggestionKind::Channels => "Channels",
        SuggestionKind::Dates => "Date options",
        SuggestionKind::Values => "Values",
    }
}

/// The popout for `text`, with the cursor at its end (the text box does not report where its
/// cursor is).
#[must_use]
pub fn model(app: &App, text: &str) -> Vec<SectionModel> {
    search_suggestions(app, text, text.len())
        .into_iter()
        .map(|section| SectionModel {
            kind: section.kind,
            title: title(section.kind),
            items: section.items,
        })
        .collect()
}

/// Every row of the popout, in order: what the arrow keys step through.
#[must_use]
pub fn flat(sections: &[SectionModel]) -> Vec<&Suggestion> {
    sections
        .iter()
        .flat_map(|section| section.items.iter())
        .collect()
}

/// The row after (`down`) or before the `selected` one, wrapping
/// (`useMessageSearchAutocomplete.ts` `ArrowDown`/`ArrowUp`); `None` when there is none.
#[must_use]
pub fn step(selected: Option<usize>, total: usize, down: bool) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match (selected, down) {
        (None, true) => 0,
        (None, false) => total - 1,
        (Some(at), true) => (at + 1) % total,
        (Some(at), false) => (at + total - 1) % total,
    })
}

/// The popout card; the `selected` row (by its place in [`flat`]) is highlighted.
pub fn view<'a>(sections: &[SectionModel], selected: Option<usize>) -> Element<'a, Message> {
    let mut list = Column::new().spacing(4.0).padding(4.0);
    let mut index = 0;
    for section in sections {
        let title = text(section.title.to_uppercase())
            .size(HEADER_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(palette::text::muted);
        // The recent searches' header ends with "Clear" (`HistorySection.tsx`, #395).
        let header: Element<'a, Message> = if section.kind == SuggestionKind::Recent {
            row![title, space().width(Fill), clear_button()]
                .align_y(Center)
                .into()
        } else {
            title.into()
        };
        let mut rows = Column::new().push(container(header).padding(Padding {
            top: 2.0,
            bottom: 4.0,
            left: 8.0,
            right: 8.0,
        }));
        for item in &section.items {
            rows = rows.push(option(section.kind, item, selected == Some(index)));
            index += 1;
        }
        list = list.push(rows);
    }
    container(scrollable(list).style(palette::scrollable::default))
        .width(WIDTH)
        .max_height(MAX_HEIGHT)
        .style(surface(Part::SearchPopout, |theme: &Theme| {
            let colors = theme.colors();
            // `.popoutContainer`: `--form-surface-background`, the lighter shadow in the
            // light theme (`MessageSearchBar.module.css:143-155`).
            container::Style {
                background: Some(palette::form_surface(theme).into()),
                text_color: Some(colors.text_primary),
                border: Border {
                    color: colors.background_modifier_accent,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                shadow: palette::popout_shadow(theme),
                ..container::Style::default()
            }
        }))
        .on_glass(Part::SearchPopout, 8.0)
}

/// "Clear" with its trash icon, in the header's muted text, brighter when hovered.
fn clear_button<'a>() -> Element<'a, Message> {
    button(
        row![
            svg(icons::svg(IconName::Trash))
                .width(CLEAR_ICON)
                .height(CLEAR_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
            text(CLEAR).size(HEADER_SIZE).font(FONT_SANS_SEMIBOLD),
        ]
        .spacing(4.0)
        .align_y(Center),
    )
    .padding(0)
    .on_press(Message::ClearRecent)
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        button::Style {
            text_color: if status == button::Status::Hovered {
                colors.text_primary
            } else {
                colors.text_tertiary
            },
            ..button::Style::default()
        }
    })
    .into()
}

/// `.option`: a filter as a chip (`.searchFilter`) with its hint, a recent search in muted
/// small text, anything else as its label and hint.
fn option<'a>(kind: SuggestionKind, item: &Suggestion, selected: bool) -> Element<'a, Message> {
    let label: Element<'a, Message> = match kind {
        SuggestionKind::Filters => container(
            text(item.label.clone())
                .size(DETAIL_SIZE)
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None),
        )
        .padding([3.0, 8.0])
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary_alt.into()),
                border: Border {
                    color: colors.background_modifier_accent,
                    width: 1.0,
                    radius: 6.0.into(),
                },
                ..container::Style::default()
            }
        })
        .into(),
        SuggestionKind::Recent => text(item.label.clone())
            .size(DETAIL_SIZE)
            .line_height(Pixels(18.0))
            .wrapping(Wrapping::None)
            .style(palette::text::muted)
            .into(),
        _ => text(item.label.clone())
            .size(OPTION_SIZE)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .into(),
    };
    // `.optionDescription { white-space: nowrap; overflow: hidden; text-overflow: ellipsis }`
    // (`MessageSearchBar.module.css:279-288`): a hint that does not fit beside its label
    // ends with an ellipsis (#1268).
    let label_width = match kind {
        SuggestionKind::Filters => {
            measure_text(&item.label, FONT_SANS_MEDIUM, DETAIL_SIZE) + 2.0 * CHIP_PADDING
        }
        SuggestionKind::Recent => measure_text(&item.label, FONT_SANS, DETAIL_SIZE),
        _ => measure_text(&item.label, FONT_SANS_MEDIUM, OPTION_SIZE),
    };
    let room = (ROW_ROOM - label_width - ROW_GAP).max(0.0);
    let detail = item.detail.as_deref().map(|detail| {
        text(ellipsize_in(detail, room, DETAIL_SIZE, FONT_SANS))
            .size(DETAIL_SIZE)
            .line_height(Pixels(16.0))
            .wrapping(Wrapping::None)
            .style(palette::text::muted)
    });
    button(
        container(row![label].push(detail).spacing(ROW_GAP).align_y(Center))
            .width(Fill)
            .clip(true),
    )
    .width(Fill)
    .padding([3.0, 8.0])
    .on_press(Message::Pick(item.clone()))
    .style(move |theme: &Theme, status| {
        // The row the arrow keys are on looks hovered (`selectedIndex`, #395).
        let status = if selected {
            button::Status::Hovered
        } else {
            status
        };
        palette::button::ghost(theme, status)
    })
    .into()
}
