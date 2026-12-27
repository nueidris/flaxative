//! The full profile's "Mutual friends" and mutual communities/groups tabs (`ProfileBody.tsx`
//! `renderMutualFriendsList`, `renderMutualCommunitiesGroupsList`; `MutualFriendItem.tsx`,
//! `MutualGroupItem.tsx`, `MutualGuildItem.tsx`; `.mutualFriendsList`, `.mutualFriendItem`,
//! `.emptyState` of `UserProfileModal.module.css`).

use flaxative_core::selectors::profile::{MutualPlace, ProfileModalModel};
use iced::widget::text::Wrapping;
use iced::widget::{Column, Space, column, container, image, mouse_area, row, svg, text};
use iced::{Center, Color, Fill, Length, Padding, border};

use super::Message;
use crate::Element;
use crate::screens::main::media::{self, Animate};
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::widgets::avatar;

/// `.mutualFriendsList { gap: 0.125rem }`; `.mutualFriendItem { gap: 0.75rem;
/// padding: 0.375rem 0.5rem; border-radius: 0.25rem }`; 2.5rem icons.
const LIST_GAP: f32 = 2.0;
const ITEM_GAP: f32 = 12.0;
const ITEM_PADDING: Padding = Padding {
    top: 6.0,
    right: 8.0,
    bottom: 6.0,
    left: 8.0,
};
const ITEM_RADIUS: f32 = 4.0;
const ICON: f32 = 40.0;
/// `.emptyState { padding: 2rem; gap: 0.5rem; font-size: 0.875rem }`, a 3rem icon at 50 %.
const EMPTY_PADDING: f32 = 32.0;
const EMPTY_ICON: f32 = 48.0;

/// "Mutual friends": a row per friend (avatar, name, tag); a click opens their profile.
pub fn friends<'a>(model: &ProfileModalModel, media: &media::State) -> Element<'a, Message> {
    if model.mutual_friends.is_empty() {
        return empty(model.empty_friends);
    }
    let rows = model.mutual_friends.iter().map(|friend| {
        let picture = avatar::view_on(
            media.avatar(&friend.avatar, Animate::No),
            ICON,
            None,
            Color::TRANSPARENT,
        );
        item(
            picture,
            &friend.name,
            Some(&friend.tag),
            Message::MutualFriend(friend.user_id),
        )
    });
    Column::with_children(rows)
        .spacing(LIST_GAP)
        .width(Fill)
        .into()
}

/// The mutual groups, a line, then the mutual communities; a click goes there.
pub fn places<'a>(model: &ProfileModalModel, media: &media::State) -> Element<'a, Message> {
    if model.mutual_places.is_empty() {
        return empty(model.empty_places);
    }
    let mut list = Column::new().spacing(LIST_GAP).width(Fill);
    let mut groups_seen = false;
    for place in &model.mutual_places {
        match place {
            MutualPlace::Group { channel_id, name } => {
                groups_seen = true;
                let icon = acronym_disc(name, crate::screens::main::group_dm_color(*channel_id));
                list = list.push(item(icon, name, None, Message::Group(*channel_id)));
            }
            MutualPlace::Guild {
                guild_id,
                name,
                nick,
                icon,
            } => {
                if std::mem::take(&mut groups_seen) {
                    // `.mutualSectionDivider { margin: 0.25rem 0.5rem }`.
                    list = list.push(
                        container(container(Space::new()).width(Fill).height(1).style(
                            |theme: &Theme| container::Style {
                                background: Some(theme.colors().background_modifier_accent.into()),
                                ..container::Style::default()
                            },
                        ))
                        .padding([4, 8]),
                    );
                }
                let picture: Element<'a, Message> = match icon
                    .as_ref()
                    .and_then(|icon| media.image(icon, Animate::No))
                {
                    Some(handle) => image(handle)
                        .width(ICON)
                        .height(ICON)
                        .border_radius(crate::theme::view_corner(ICON / 2.0))
                        .into(),
                    None => acronym_disc(name, 0),
                };
                list = list.push(item(
                    picture,
                    name,
                    nick.as_deref(),
                    Message::Guild(*guild_id),
                ));
            }
        }
    }
    list.into()
}

/// A row: the 40 px icon, the name and, when there is one, the line under it.
fn item<'a>(
    icon: Element<'a, Message>,
    name: &str,
    under: Option<&str>,
    on_press: Message,
) -> Element<'a, Message> {
    let mut info = column![
        text(name.to_owned())
            .size(14.0)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            })
    ];
    if let Some(under) = under {
        info = info.push(
            text(under.to_owned())
                .size(12.0)
                .wrapping(Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        );
    }
    let frame = container(icon).center(Length::Fixed(ICON));
    let body = row![frame, container(info).width(Fill).clip(true)]
        .spacing(ITEM_GAP)
        .align_y(Center);
    let button = iced::widget::button(body)
        .width(Fill)
        .padding(ITEM_PADDING)
        .on_press(on_press)
        .style(|theme: &Theme, status| {
            let hovered = matches!(
                status,
                iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed
            );
            iced::widget::button::Style {
                background: hovered.then(|| theme.colors().background_modifier_hover.into()),
                border: border::rounded(ITEM_RADIUS),
                ..iced::widget::button::Style::default()
            }
        });
    mouse_area(button)
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

/// A disc with the place's initials, for a group or a community without an icon.
fn acronym_disc<'a>(name: &str, color: u32) -> Element<'a, Message> {
    let fill = if color == 0 {
        None
    } else {
        Some(crate::screens::main::profile_popout::rgb(color))
    };
    container(
        text(crate::screens::main::acronym(name))
            .size(14.0)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .center(Length::Fixed(ICON))
    .style(move |theme: &Theme| container::Style {
        background: Some(fill.unwrap_or(theme.colors().background_secondary).into()),
        border: border::rounded(ICON / 2.0),
        ..container::Style::default()
    })
    .into()
}

/// `.emptyState`: the people icon over `label`.
fn empty<'a>(label: &str) -> Element<'a, Message> {
    let icon = svg(icons::svg(IconName::UsersThree))
        .width(EMPTY_ICON)
        .height(EMPTY_ICON)
        .opacity(0.5_f32)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_tertiary),
        });
    container(
        column![
            icon,
            text(label.to_owned())
                .size(14.0)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                })
        ]
        .spacing(8)
        .align_x(Center),
    )
    .padding(EMPTY_PADDING)
    .center_x(Fill)
    .into()
}
