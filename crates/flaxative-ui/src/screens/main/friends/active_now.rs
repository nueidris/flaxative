//! The wide Friends page's Active now sidebar (official ActiveNowSidebar.tsx).

use flaxative_core::selectors::profile::VoiceActivity;
use flaxative_core::social::active_now::{self, Activity, RoomAction};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, Avatar, UserAction};
use fluxer_proto::Snowflake;
use iced::widget::text::Wrapping;
use iced::widget::{Column, Row, button, column, container, row, scrollable, text};
use iced::{Center, Fill, Padding};

use super::{Message, State};
use crate::Element;
use crate::screens::main::media::{self, Animate};
use crate::screens::main::{profile_modal, profile_popout};
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_SEMIBOLD};
use crate::theme::{Theme, palette};
use crate::widgets::{avatar, panel::panel};

const SIDEBAR_WIDTH: f32 = 352.0; // 22rem
const HIDE_AT: f32 = 1100.0; // 68.75rem container query

pub fn visible(app: &App, window_width: Option<f32>) -> bool {
    window_width.is_some_and(|width| width > HIDE_AT) && active_now::shown(app)
}

pub fn avatars(app: &App) -> impl Iterator<Item = Avatar> {
    active_now::activities(app)
        .into_iter()
        .flat_map(|card| card.participants.into_iter().take(active_now::MAX_AVATARS))
        .map(|participant| participant.avatar)
}

pub(super) fn navigate(
    state: &mut State,
    app: &App,
    channel: Snowflake,
    join: bool,
) -> Vec<UserAction> {
    if !super::shown(app, state) {
        return Vec::new();
    }
    let Some(card) = active_now::activities(app)
        .into_iter()
        .find(|card| card.target.channel_id == channel)
    else {
        return Vec::new();
    };
    if join && card.action.is_none() {
        return Vec::new();
    }
    state.opened_over = None;
    let guild_id = card.target.guild_id;
    let mut actions = profile_modal::go_to_voice(guild_id, channel);
    if join && card.action == Some(RoomAction::Join) {
        // Direct voice connection, not StartCall: never ring participants. The
        // existing reducer still runs its channel-full and multi-device checks.
        actions.push(UserAction::JoinVoice {
            guild_id,
            channel_id: channel,
        });
    }
    actions
}

pub fn view<'a>(app: &App, media: &media::State) -> Element<'a, Message> {
    let cards = active_now::activities(app);
    let body: Element<'a, Message> = if cards.is_empty() {
        let empty = column![
            text("It's quiet for now...")
                .size(14)
                .font(FONT_SANS_SEMIBOLD),
            text("When friends are active in voice channels, their activity will appear here.")
                .size(12)
                .align_x(Center)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        ]
        .spacing(12)
        .align_x(Center);
        container(empty)
            .center_x(Fill)
            .center_y(Fill)
            .padding(24)
            .into()
    } else {
        let cards = cards
            .iter()
            .fold(Column::new().spacing(12), |column, activity| {
                column.push(card(activity, media))
            });
        scrollable(container(cards).padding(Padding {
            left: 16.0,
            right: 16.0,
            bottom: 16.0,
            ..Padding::ZERO
        }))
        .width(Fill)
        .height(Fill)
        .into()
    };
    panel(
        Part::ActiveNow,
        |theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary_lighter.into()),
            ..container::Style::default()
        },
        container(column![
            container(text("Active Now").size(20).font(FONT_SANS_BOLD)).padding([16.0, 16.0]),
            body,
        ])
        .width(SIDEBAR_WIDTH)
        .height(Fill),
    )
}

fn card<'a>(activity: &Activity, media: &media::State) -> Element<'a, Message> {
    let target = activity.target;
    let context = VoiceActivity {
        guild_id: target.guild_id,
        channel_id: target.channel_id,
        channel_name: activity.channel_name.clone(),
        guild_name: activity.guild_name.clone(),
    };
    let visible = activity.participants.iter().take(active_now::MAX_AVATARS);
    let mut faces = visible
        .clone()
        .fold(Row::new().spacing(4).align_y(Center), |row, person| {
            row.push(avatar::view(
                media.avatar(&person.avatar, Animate::No),
                f32::from(active_now::AVATAR_SIZE),
                None,
            ))
        });
    let overflow = activity
        .participants
        .len()
        .saturating_sub(active_now::MAX_AVATARS);
    if overflow != 0 {
        faces = faces.push(text(format!("+{overflow}")).size(12));
    }
    let names = visible
        .map(|person| person.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let roster: Option<Element<'a, Message>> = (!names.is_empty()).then(|| {
        row![
            faces,
            container(text(names).size(12).wrapping(Wrapping::None)).clip(true)
        ]
        .align_y(Center)
        .spacing(8)
        .into()
    });
    let action_label = if activity.action == Some(RoomAction::Open) {
        "Open voice"
    } else {
        "Join voice"
    };
    let action = button(text(action_label).size(13))
        .width(Fill)
        .on_press_maybe(
            activity
                .action
                .map(|_| Message::JoinActivity(target.channel_id)),
        )
        .style(palette::button::secondary);
    profile_popout::voice_card_with(
        &context,
        activity.streaming,
        Message::OpenActivity(target.channel_id),
        Some(
            Column::new()
                .push(roster)
                .push(action)
                .spacing(8)
                .padding(Padding {
                    top: 4.0,
                    ..Padding::ZERO
                })
                .into(),
        ),
    )
}
