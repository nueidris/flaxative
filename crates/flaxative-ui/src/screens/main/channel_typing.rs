//! Guild channel-row typing indicator and the Appearance preview use the same model and
//! drawing code. Canonical ChannelItem.tsx: selected channels have no row indicator;
//! known, nonblocked typing users only, at most five avatars in the avatars mode.
//! The gateway expiry and self-exclusion remain in flaxative-core::typing.
use flaxative_core::selectors::members::display_name;
use flaxative_core::{App, Avatar, typing_users};
use fluxer_proto::Snowflake;
use fluxer_proto::models::RelationshipType;
use fluxer_proto::prefs::ChannelTypingMode;
use iced::widget::{Stack, container, row, svg, text};
use iced::{Center, Padding};

use super::media::{self, Animate};
use crate::Element;
use crate::theme::{
    Theme,
    icons::{self, IconName},
};
use crate::widgets::{avatar, tooltip::tooltip_for};

const MAX_AVATARS: usize = 5;
const AVATAR_SIZE: f32 = 12.0;
const AVATAR_STEP: f32 = 9.0;
const DOTS_SIZE: f32 = 20.0;

/// Presence of the model means the row has typing dots; the avatar list is empty in
/// indicator-only mode. Hidden mode has no model (nor image demand).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Indicator {
    pub avatars: Vec<Avatar>,
    pub remaining: usize,
    pub tooltip: String,
}

#[must_use]
pub fn model(
    app: &App,
    channel: Snowflake,
    guild: Option<Snowflake>,
    selected: bool,
) -> Option<Indicator> {
    let mode =
        flaxative_core::selectors::settings_pages::accessibility(app).channel_typing_indicator_mode;
    if selected || mode == ChannelTypingMode::Hidden {
        return None;
    }
    let users: Vec<_> = typing_users(app, channel)
        .into_iter()
        .filter(|&id| app.users.get(id).is_some())
        .filter(|&id| {
            !flaxative_core::social::relationship(app, id)
                .is_some_and(|r| r.r#type == RelationshipType::Blocked)
        })
        .collect();
    if users.is_empty() {
        return None;
    }
    let names: Vec<_> = users
        .iter()
        .take(4)
        .map(|&id| display_name(app, id, guild))
        .collect();
    let (avatars, remaining) = if mode == ChannelTypingMode::Avatars {
        let avatars = users
            .iter()
            .take(MAX_AVATARS)
            .map(|&id| media::user_avatar(app, id, guild))
            .collect();
        (avatars, users.len().saturating_sub(MAX_AVATARS))
    } else {
        (Vec::new(), 0)
    };
    Some(Indicator {
        avatars,
        remaining,
        tooltip: super::composer::status_rail::typing_summary(&names)
            .expect("at least one presentable typing user"),
    })
}

/// The official preview uses three synthetic avatars; never requests media for them.
#[must_use]
pub fn preview(mode: ChannelTypingMode) -> Option<Indicator> {
    if mode == ChannelTypingMode::Hidden {
        return None;
    }
    Some(Indicator {
        avatars: if mode == ChannelTypingMode::Avatars {
            (1..=3).map(Avatar::Default).collect()
        } else {
            Vec::new()
        },
        remaining: 0,
        tooltip: "Kenji, Amara and Mateo are typing...".to_owned(),
    })
}

/// One compact 20px dots glyph and, when requested, overlapping 12px avatars.
/// Dots are static, as in the native DM typing pill; no new animation clock.
pub fn view<'a, M: 'a>(indicator: &Indicator, media: Option<&media::State>) -> Element<'a, M> {
    let mut content = row![
        svg(icons::svg(IconName::DotsThree))
            .width(DOTS_SIZE)
            .height(DOTS_SIZE)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_secondary),
            })
    ]
    .align_y(Center)
    .spacing(2);
    if !indicator.avatars.is_empty() {
        #[expect(clippy::cast_precision_loss, reason = "at most five avatars")]
        let width = AVATAR_SIZE + AVATAR_STEP * (indicator.avatars.len() - 1) as f32;
        let mut stack = Stack::new().width(width).height(AVATAR_SIZE);
        for (index, picture) in indicator.avatars.iter().enumerate() {
            let source = match (picture, media) {
                (Avatar::Default(index), _) => avatar::Source::Default(*index),
                (picture, Some(media)) => media.avatar(picture, Animate::No),
                (Avatar::Remote(_), None) => avatar::Source::Placeholder,
            };
            #[expect(clippy::cast_precision_loss, reason = "at most five avatars")]
            let left = AVATAR_STEP * index as f32;
            stack = stack.push(container(avatar::view(source, AVATAR_SIZE, None)).padding(
                Padding {
                    left,
                    ..Padding::ZERO
                },
            ));
        }
        content = content.push(stack);
    }
    if indicator.remaining > 0 {
        content = content.push(text(format!("+{}", indicator.remaining)).size(10));
    }
    tooltip_for(
        content,
        &indicator.tooltip,
        iced::widget::tooltip::Position::Top,
    )
    .into()
}
