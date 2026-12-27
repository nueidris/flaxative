//! The friends page's header, search, sections, rows and empty states
//! (`DMFriendsView.module.css`, `FriendsListSection.module.css`, `FriendListItem.module.css`,
//! `EmptyStateView.module.css`, `--friend-row-*` of `app/globals.css:290-300`).

use flaxative_core::App;
use flaxative_core::presence::CustomStatusView;
use flaxative_core::social::{
    EmptyState, FriendButton, FriendButtonKind, FriendRowModel, FriendSection, FriendSubtext,
    FriendsPageModel, FriendsTabModel,
};
use flaxative_core::theme_css::Part;
use fluxer_proto::UserStatus;
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, column, container, row, scrollable, space, stack, svg, text};
use iced::{Center, Color, Fill, Padding, Pixels, border};

use super::{Message, State};
use crate::Element;
use crate::screens::main::header::{bar_style, framed};
use crate::screens::main::media::{self, Animate};
use crate::screens::main::status_popout::{self, RowLine};
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::palette::mix;
use crate::theme::{DARK, Theme, palette, skin, view_theme};
use crate::widgets::inline_flow::measure_text;
use crate::widgets::panel::panel;
use crate::widgets::tag_chip::{self, ChipSize};
use crate::widgets::{avatar, badge, popout};

/// `.titleIcon { height: 1.5rem }`.
const TITLE_ICON: f32 = 24.0;
/// `.titleSection { gap: 0.5rem }`, `.headerContent { gap: 1rem }`.
const TITLE_GAP: f32 = 8.0;
const HEADER_GAP: f32 = 16.0;
/// `.divider { height: 1.5rem; width: 0.0625rem }`.
const DIVIDER_HEIGHT: f32 = 24.0;
/// `.tabsInner { gap: 0.5rem; padding: 0.25rem }`.
const TABS_GAP: f32 = 8.0;
/// `.tabButton { padding: 0.25rem 0.75rem; border-radius: 0.375rem; font-size: 1rem;
/// line-height: 1.5rem }`.
const TAB_PADDING: [f32; 2] = [4.0, 12.0];
const TAB_RADIUS: f32 = 6.0;
const TAB_SIZE: f32 = 16.0;
const TAB_LINE: f32 = 24.0;
/// `.searchWrapper { padding: 0.75rem 1rem 0 }`, `.content { gap: 0.75rem }`.
const SEARCH_PADDING: Padding = Padding {
    top: 12.0,
    right: 16.0,
    bottom: 0.0,
    left: 16.0,
};
const CONTENT_GAP: f32 = 12.0;
/// `.searchIcon { height: 1.25rem }`.
const SEARCH_ICON: f32 = 20.0;
/// `.friendsListContainer { padding: 1rem }`.
const LIST_PADDING: f32 = 16.0;
/// `.sectionTitle { margin-bottom: 1rem; font-size: 0.75rem; line-height: 1rem }`;
/// `.sectionContentWithMargin { margin-bottom: 2rem }`.
const SECTION_TITLE_SIZE: f32 = 12.0;
const SECTION_TITLE_LINE: f32 = 16.0;
const SECTION_TITLE_GAP: f32 = 16.0;
const SECTION_GAP: f32 = 32.0;
/// `--friend-row-padding-block: 0.75rem; --friend-row-padding-inline: 1rem`.
const ROW_PADDING: Padding = Padding {
    top: 12.0,
    right: 16.0,
    bottom: 12.0,
    left: 16.0,
};
/// `--friend-row-separator-inset: 0 0.4rem 0 var(--spacing-2)`,
/// `--friend-row-separator-radius: 0.375rem`.
const SEPARATOR_INSET_LEFT: f32 = 8.0;
const SEPARATOR_INSET_RIGHT: f32 = 6.4;
const ROW_RADIUS: f32 = 6.0;
/// `--friend-row-content-gap: 0.75rem`, `--friend-row-avatar-size: 2.25rem`.
const ROW_GAP: f32 = 12.0;
pub const AVATAR: f32 = 36.0;
/// `.friendName { line-height: 1.25rem; font-weight: 600 }`; `.friendTag { font-size:
/// 0.75rem }`; `.friendNameRow { gap: 0.375rem }`.
const NAME_SIZE: f32 = 16.0;
const NAME_LINE: f32 = 20.0;
const TAG_SIZE: f32 = 12.0;
const NAME_ROW_GAP: f32 = 6.0;
/// `.friendSubtext { font-size: 0.6875rem; line-height: 1rem }`.
const SUBTEXT_SIZE: f32 = 11.0;
const SUBTEXT_LINE: f32 = 16.0;
/// `--friend-row-action-size: 2.25rem; --friend-row-action-gap: 0.5rem`; `.iconSize`
/// 1.25 rem.
const ACTION_SIZE: f32 = 36.0;
const ACTION_GAP: f32 = 8.0;
const ACTION_ICON: f32 = 20.0;
/// `.icon { height: 4rem; margin-bottom: 1rem }`, `.title { font-size: 1.25rem;
/// margin-bottom: 0.5rem }`, `.subtitle { max-width: 28rem }`, `.container { padding: 2rem }`.
const EMPTY_ICON: f32 = 64.0;
const EMPTY_TITLE_SIZE: f32 = 20.0;
const EMPTY_SUBTITLE_MAX: f32 = 448.0;

/// The page: the header (title, tabs), then the search and the tab's body.
pub fn view<'a>(
    app: &App,
    page: &FriendsPageModel,
    state: &'a State,
    media: &media::State,
) -> Element<'a, Message> {
    let body: Element<'a, Message> = match (&page.add_friend, &page.empty) {
        (Some(form), _) => super::add::view(form, &state.input),
        (None, Some(empty)) => empty_view(empty),
        (None, None) => scrollable(sections(app, &page.sections, media, state))
            .height(Fill)
            .into(),
    };
    let content = Column::new()
        .push(page.search_placeholder.as_deref().map(|placeholder| {
            container(search(placeholder, &page.search)).padding(SEARCH_PADDING)
        }))
        .push(container(body).height(Fill))
        .spacing(CONTENT_GAP)
        .height(Fill);
    let content = panel(
        Part::FriendsContent,
        |_: &Theme| container::Style::default(),
        container(content).width(Fill).height(Fill),
    );
    let gap = view_theme()
        .skin()
        .and_then(|skin| skin.gaps(Part::FriendsColumn).1)
        .unwrap_or(0.0);
    container(column![header(page), content].spacing(gap))
        .width(Fill)
        .height(Fill)
        .style(skin::surface(Part::Friends, bar_style))
        .into()
}

/// The header: "My friends" with its icon, a divider, the tabs.
fn header<'a>(page: &FriendsPageModel) -> Element<'a, Message> {
    let layout = DARK.layout;
    let title = row![
        svg(icons::svg(IconName::UsersThree))
            .width(TITLE_ICON)
            .height(TITLE_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(page.title)
            .size(TAB_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None),
    ]
    .spacing(TITLE_GAP)
    .align_y(Center);
    let divider = container(space().width(1).height(DIVIDER_HEIGHT)).style(|theme: &Theme| {
        container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        }
    });
    let tabs = page
        .tabs
        .iter()
        .fold(row![].spacing(TABS_GAP).padding(4), |tabs, tab| {
            tabs.push(tab_button(tab))
        })
        .align_y(Center);
    let bar = container(
        row![title, divider, tabs]
            .spacing(HEADER_GAP)
            .align_y(Center),
    )
    .width(Fill)
    .height(layout.header_height - 1.0)
    .center_y(layout.header_height - 1.0)
    .padding(Padding {
        left: DARK.spacing.s4,
        right: DARK.spacing.s4,
        ..Padding::ZERO
    })
    .style(skin::surface(Part::ChannelHeaderInner, bar_style));
    framed(Part::ChannelHeader, bar)
}

/// A tab (`.tabButton`): selected in `--background-modifier-selected`, "Add friend" in the
/// brand colour; Pending with its badge.
fn tab_button<'a>(tab: &FriendsTabModel) -> Element<'a, Message> {
    let primary = tab.primary;
    let active = tab.selected && !primary;
    let label = row![
        text(tab.label.clone())
            .size(TAB_SIZE)
            .line_height(Pixels(TAB_LINE))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
    ]
    .push(tab.badge.map(badge::mention))
    .spacing(8)
    .align_y(Center);
    button(label)
        .padding(TAB_PADDING)
        .on_press(Message::Tab(tab.tab))
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let (background, color) = if primary {
                let fill = if hovered {
                    Color {
                        a: 0.9,
                        ..colors.brand_primary
                    }
                } else {
                    colors.brand_primary
                };
                (Some(fill), colors.brand_primary_fill)
            } else if active {
                (
                    Some(colors.background_modifier_selected),
                    colors.text_primary,
                )
            } else if hovered {
                (Some(colors.background_modifier_hover), colors.text_primary)
            } else {
                (None, colors.text_primary_muted)
            };
            button::Style {
                background: background.map(Into::into),
                text_color: color,
                border: border::rounded(TAB_RADIUS),
                ..button::Style::default()
            }
        })
        .into()
}

/// The search field with its magnifying glass.
fn search<'a>(placeholder: &str, value: &str) -> Element<'a, Message> {
    let input = crate::widgets::text_input::synced(placeholder, value)
        .on_input(Message::Search)
        .padding(Padding {
            top: 10.0,
            right: 16.0,
            bottom: 10.0,
            left: 16.0 + SEARCH_ICON + 8.0,
        });
    stack![
        input,
        container(
            svg(icons::svg(IconName::MagnifyingGlass))
                .width(SEARCH_ICON)
                .height(SEARCH_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_secondary),
                }),
        )
        .padding(Padding {
            left: 12.0,
            ..Padding::ZERO
        })
        .height(Fill)
        .center_y(Fill),
    ]
    .into()
}

/// The sections, `{title} — {count}` each over its rows.
fn sections<'a>(
    app: &App,
    sections: &[FriendSection],
    media: &media::State,
    state: &State,
) -> Element<'a, Message> {
    let last = sections.len().saturating_sub(1);
    let column = sections
        .iter()
        .enumerate()
        .fold(Column::new(), |column, (index, section)| {
            let title = text(format!("{} — {}", section.title, section.count))
                .size(SECTION_TITLE_SIZE)
                .line_height(Pixels(SECTION_TITLE_LINE))
                .font(FONT_SANS_SEMIBOLD)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                });
            let rows = section
                .rows
                .iter()
                .enumerate()
                .fold(Column::new(), |rows, (n, model)| {
                    let menu_open = state.menu.is_some_and(|(user, _)| user == model.user);
                    let line = status_popout::friend_line(app, model);
                    let chip = friend_chip(app, model.user, media);
                    rows.push(row_view(
                        model,
                        line.as_ref(),
                        chip,
                        n > 0,
                        menu_open,
                        media,
                    ))
                });
            column
                .push(container(title).padding(Padding {
                    left: LIST_PADDING,
                    right: LIST_PADDING,
                    bottom: SECTION_TITLE_GAP,
                    ..Padding::ZERO
                }))
                .push(container(rows).padding(Padding {
                    bottom: if index == last { 0.0 } else { SECTION_GAP },
                    ..Padding::ZERO
                }))
        });
    container(column)
        .padding(Padding {
            top: LIST_PADDING,
            bottom: LIST_PADDING,
            ..Padding::ZERO
        })
        .width(Fill)
        .into()
}

/// The chip of the community tag `user` wears (#1530), its badge from `media`.
fn friend_chip(
    app: &App,
    user: fluxer_proto::Snowflake,
    media: &media::State,
) -> Option<tag_chip::ChipArt> {
    let chip = flaxative_core::guild_tags::tag_chip(app, user, None, None)?;
    let images = status_popout::images(media, status_popout::endpoints(app));
    Some(tag_chip::art(&chip, ChipSize::Dense, images.as_ref()))
}

/// One row (`FriendListItem.tsx`): a click opens the profile; the separator above every row
/// but the first; the menu's row stays highlighted while its menu is open.
fn row_view<'a>(
    model: &FriendRowModel,
    line: Option<&RowLine>,
    chip: Option<tag_chip::ChipArt>,
    separator: bool,
    menu_open: bool,
    media: &media::State,
) -> Element<'a, Message> {
    let backdrop = crate::theme::view_color(|colors| colors.background_secondary_lighter);
    let offline = matches!(model.status, UserStatus::Offline | UserStatus::Invisible);
    let picture = avatar::view_on(
        media.avatar(&model.avatar, Animate::No),
        AVATAR,
        Some(model.status.clone()),
        backdrop,
    );
    let name_text = |shown: String| {
        text(shown)
            .size(NAME_SIZE)
            .line_height(Pixels(NAME_LINE))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
    };
    // The community tag the friend wears (#1530), after the name: the name is cut first, then
    // the chip dropped ([`tag_chip::fit`]), in what the username (while the menu is open)
    // leaves.
    let name: Element<'a, Message> = match chip {
        Some(art) => {
            let username = menu_open.then(|| {
                measure_text(&model.tag, crate::theme::fonts::FONT_SANS, TAG_SIZE).ceil()
                    + NAME_ROW_GAP
            });
            tag_chip::name_line_within(
                move |room| room - username.unwrap_or(0.0),
                model.name.clone(),
                FONT_SANS_SEMIBOLD,
                NAME_SIZE,
                NAME_LINE,
                Some(art),
                ChipSize::Dense,
                |theme: &Theme| theme.colors().background_secondary_lighter,
                |guild_id, bounds| Message::OpenTagCard { guild_id, bounds },
                move |shown, _| name_text(shown).into(),
            )
        }
        None => name_text(model.name.clone()).into(),
    };
    let name = row![name]
        .push(menu_open.then(|| {
            text(model.tag.clone())
                .size(TAG_SIZE)
                .line_height(Pixels(16.0))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                })
        }))
        .spacing(NAME_ROW_GAP)
        .align_y(Center);
    let subtext_color = move |theme: &Theme| {
        let colors = theme.colors();
        let base = if offline {
            colors.text_tertiary
        } else {
            colors.text_primary_muted
        };
        Color { a: 0.85, ..base }
    };
    // A friend playing without a custom status: the game takes the line; with one, the
    // controller icon at the row's end (Game activity spec §9.1).
    let subtext: Element<'a, Message> = match line {
        Some(RowLine::Playing(name)) => status_popout::playing_line_view(
            status_popout::playing(name),
            SUBTEXT_SIZE,
            SUBTEXT_LINE,
            subtext_color,
        ),
        _ => text(subtext_line(&model.subtext))
            .size(SUBTEXT_SIZE)
            .line_height(Pixels(SUBTEXT_LINE))
            .font(crate::theme::fonts::FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(subtext_color(theme)),
            })
            .into(),
    };
    let game = status_popout::row_game_icon(line, subtext_color);
    let info = row![picture, column![name, subtext].spacing(1).width(Fill)]
        .spacing(ROW_GAP)
        .align_y(Center)
        .width(Fill);
    let actions = model
        .buttons
        .iter()
        .fold(row![].spacing(ACTION_GAP), |actions, each| {
            actions.push(action_button(each, menu_open))
        })
        .align_y(Center);
    let content = row![info]
        .push(game.map(|game| {
            container(game).padding(Padding {
                left: ACTION_GAP,
                right: ACTION_GAP,
                ..Padding::ZERO
            })
        }))
        .push(actions)
        .align_y(Center);
    let user = model.user;
    let row = button(container(content).padding(ROW_PADDING))
        .padding(0)
        .width(Fill)
        .on_press(Message::OpenProfile(user))
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered =
                menu_open || matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then(|| colors.background_modifier_hover.into()),
                text_color: colors.text_primary,
                border: border::rounded(ROW_RADIUS),
                ..button::Style::default()
            }
        });
    let line =
        container(space().width(Fill).height(1)).style(move |theme: &Theme| container::Style {
            background: separator.then(|| theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        });
    column![
        container(line).padding(Padding {
            left: SEPARATOR_INSET_LEFT,
            right: SEPARATOR_INSET_RIGHT,
            ..Padding::ZERO
        }),
        container(row).padding(Padding {
            left: SEPARATOR_INSET_LEFT,
            right: SEPARATOR_INSET_RIGHT,
            ..Padding::ZERO
        }),
    ]
    .into()
}

/// The line under a name: the custom status (its emoji's name for a custom emoji, as text),
/// else the store's text.
fn subtext_line(subtext: &FriendSubtext) -> String {
    match subtext {
        FriendSubtext::Text(line) => line.clone(),
        FriendSubtext::CustomStatus(CustomStatusView { text, emoji, .. }) => {
            let emoji = emoji.as_ref().and_then(|emoji| match emoji {
                flaxative_core::chat::EmojiRef::Unicode(glyph) => Some(glyph.clone()),
                flaxative_core::chat::EmojiRef::Custom { .. } => None,
            });
            [emoji, text.clone()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}

/// What a row button looks like (`.actionButton*` of `FriendListItem.module.css`):
/// its background, hovered background and glyph colour.
#[must_use]
pub fn action_colors(kind: FriendButtonKind, theme: &Theme) -> (Color, Color, Color) {
    let colors = theme.colors();
    let hover = colors.background_modifier_hover;
    let selected = colors.background_modifier_selected;
    match kind {
        FriendButtonKind::Accept => (
            mix(hover, colors.brand_primary, 14.0),
            mix(selected, colors.brand_primary, 22.0),
            mix(colors.brand_primary_foreground, colors.text_primary, 24.0),
        ),
        FriendButtonKind::Ignore => (
            mix(hover, colors.text_primary_muted, 10.0),
            mix(hover, selected, 20.0),
            colors.text_primary,
        ),
        FriendButtonKind::Cancel => (
            mix(hover, colors.status_danger, 14.0),
            mix(selected, colors.status_danger, 24.0),
            mix(colors.status_danger, colors.text_primary, 18.0),
        ),
        _ => (
            mix(hover, colors.text_primary_muted, 6.0),
            mix(hover, selected, 16.0),
            colors.text_primary_muted,
        ),
    }
}

/// A row's round button with its tooltip; "More" reports its bounds for its menu.
fn action_button<'a>(model: &FriendButton, menu_open: bool) -> Element<'a, Message> {
    let kind = model.kind;
    let icon = match kind {
        FriendButtonKind::SendMessage => IconName::ChatTeardrop,
        FriendButtonKind::More => IconName::DotsThreeVerticalBold,
        FriendButtonKind::Accept => IconName::Check,
        _ => IconName::X,
    };
    let more_open = menu_open && kind == FriendButtonKind::More;
    let glyph = svg(icons::svg(icon))
        .width(ACTION_ICON)
        .height(ACTION_ICON)
        .style(move |theme: &Theme, status| {
            let (_, _, color) = action_colors(kind, theme);
            let hovered = more_open || status == svg::Status::Hovered;
            svg::Style {
                color: Some(if hovered && kind == FriendButtonKind::More {
                    theme.colors().text_primary
                } else {
                    color
                }),
            }
        });
    let base = button(container(glyph).center(ACTION_SIZE))
        .padding(0)
        .width(ACTION_SIZE)
        .height(ACTION_SIZE)
        .style(move |theme: &Theme, status| {
            let (rest, hover, color) = action_colors(kind, theme);
            let hovered =
                more_open || matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(if hovered { hover } else { rest }.into()),
                text_color: color,
                border: border::rounded(ACTION_SIZE / 2.0),
                shadow: iced::Shadow {
                    color: palette::shadow(0.12),
                    offset: iced::Vector::new(0.0, 1.0),
                    blur_radius: 2.0,
                },
                ..button::Style::default()
            }
        });
    let user_id = model.user_id;
    let element: Element<'a, Message> = if kind == FriendButtonKind::More {
        popout::trigger(base, move |bounds| Message::More { user_id, bounds })
    } else {
        base.on_press(Message::Button(model.clone())).into()
    };
    crate::widgets::tooltip::tooltip_for(
        element,
        &model.label,
        iced::widget::tooltip::Position::Top,
    )
    .into()
}

/// An empty list (`EmptyStateView.tsx`).
fn empty_view<'a>(empty: &EmptyState) -> Element<'a, Message> {
    container(
        column![
            svg(icons::svg(IconName::UsersThree))
                .width(EMPTY_ICON)
                .height(EMPTY_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
            space().height(16),
            text(empty.title.clone())
                .size(EMPTY_TITLE_SIZE)
                .font(FONT_SANS_SEMIBOLD)
                .align_x(Center),
            space().height(8),
            container(
                text(empty.body.clone())
                    .align_x(Center)
                    .width(Fill)
                    .style(palette::text::muted),
            )
            .max_width(EMPTY_SUBTITLE_MAX),
        ]
        .align_x(Center),
    )
    .padding(32)
    .center(Fill)
    .into()
}
