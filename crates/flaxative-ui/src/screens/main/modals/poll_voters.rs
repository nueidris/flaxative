//! Who voted for each answer of a poll
//! (`fork:fluxer_app/src/features/messaging/components/modals/PollVotersModal.tsx`,
//! `PollVoterFilters.tsx`): the question as the title, a column of the answers with their
//! votes beside the list of the selected one's voters, drawn as the
//! [reactors](super::reactors) are. The list loads more as it is scrolled past 80 %.
//!
//! The content is the store's (`chat.polls.voters`); whether the modal shows is the message
//! view's state, set when an answer's votes are clicked and cleared by [`Message::Close`].

use flaxative_core::chat::{poll_model, polls};
use flaxative_core::{App, UserAction};
use fluxer_proto::Snowflake;
use iced::widget::text::LineHeight;
use iced::widget::{Column, button, container, row, scrollable, text};
use iced::{Fill, Pixels, border};

use super::reactors::{LOAD_MORE_AT, ReactorRow, people_panel};
use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::widgets::{emoji_text, modal};

/// `PollVotersModal.module.css`: `.root { width: 40rem }`, `.sidebar { width: 14rem }`.
pub const WIDTH: f32 = 640.0;
const SIDEBAR: f32 = 224.0;
const HEIGHT: f32 = 360.0;
pub const LOADING: &str = "Loading votes";
pub const EMPTY: &str = "No votes yet";

const GAP: f32 = 12.0;
const FILTER_GAP: f32 = 4.0;
const FILTER_PADDING: [f32; 2] = [8.0, 10.0];
const FILTER_SIZE: f32 = 14.0;
const FILTER_LINE: f32 = 18.0;
/// The room the sidebar's scrollbar takes from the answers.
const SCROLLBAR: f32 = 10.0;

#[derive(Clone, Debug, PartialEq)]
pub struct AnswerFilter {
    pub id: u32,
    /// "{answer}, {votes}".
    pub label: String,
    pub selected: bool,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq)]
pub struct PollVotersModel {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub title: String,
    pub answers: Vec<AnswerFilter>,
    pub rows: Vec<ReactorRow>,
    pub has_more: bool,
    pub loading: bool,
}

/// The modal's model, while the store has voters open, their poll is loaded and its voters may
/// still be seen.
#[must_use]
pub fn model(app: &App) -> Option<PollVotersModel> {
    let voters = app.chat.polls.voters.as_ref()?;
    let messages = app.messages.by_channel.get(&voters.channel_id)?;
    let record = messages.items.get(&voters.message_id)?;
    let poll = poll_model(app, &record.message).filter(|poll| poll.can_see_voters)?;
    let guild = app
        .channels
        .by_id
        .get(&voters.channel_id)
        .and_then(|channel| channel.guild_id);
    Some(PollVotersModel {
        channel_id: voters.channel_id,
        message_id: voters.message_id,
        title: emoji_text::one_line(polls::plain_text(&poll.question)).into_owned(),
        answers: poll
            .answers
            .iter()
            .map(|answer| AnswerFilter {
                id: answer.id,
                label: format!(
                    "{}, {}",
                    emoji_text::one_line(polls::plain_text(&answer.text)),
                    polls::vote_count(answer.count)
                ),
                selected: answer.id == voters.answer,
            })
            .collect(),
        rows: voters
            .users
            .iter()
            .map(|user| ReactorRow::of(app, guild, user, false))
            .collect(),
        has_more: voters.has_more,
        loading: voters.loading.is_some(),
    })
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Another answer.
    Select(u32),
    /// The list was scrolled to this share of its height (0 at the top, 1 at the end).
    Scrolled(f32),
    /// The X, the backdrop or Escape.
    Close,
}

/// Applies `message` to whether the modal is `open` and says what the store has to be told.
pub fn update(open: &mut bool, message: Message, app: &App) -> Vec<UserAction> {
    if message == Message::Close {
        *open = false;
        return vec![UserAction::ClosePollVoters];
    }
    let Some(model) = model(app) else {
        return Vec::new();
    };
    match message {
        Message::Select(answer) => vec![UserAction::OpenPollVoters {
            channel_id: model.channel_id,
            message_id: model.message_id,
            answer,
        }],
        Message::Scrolled(at) if at > LOAD_MORE_AT && model.has_more && !model.loading => {
            vec![UserAction::LoadMorePollVoters]
        }
        Message::Scrolled(_) | Message::Close => Vec::new(),
    }
}

/// `base` with the modal of `model` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &PollVotersModel,
    state: &'a media::State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, view(model, state).map(wrap), close)
}

/// The card.
pub fn view<'a>(model: &PollVotersModel, state: &'a media::State) -> Element<'a, Message> {
    let answers = Column::with_children(model.answers.iter().map(filter))
        .spacing(FILTER_GAP)
        .padding(iced::Padding::ZERO.right(SCROLLBAR))
        .width(Fill);
    let note = if model.loading { LOADING } else { EMPTY };
    let content = row![
        container(scrollable(answers).height(Fill)).width(SIDEBAR),
        people_panel(&model.rows, Some(note), state, Message::Scrolled, None),
    ]
    .spacing(GAP)
    .height(HEIGHT);
    modal::card(
        &model.title,
        Some(Message::Close),
        content.into(),
        Vec::new(),
        WIDTH,
    )
}

fn filter<'a>(answer: &AnswerFilter) -> Element<'a, Message> {
    let selected = answer.selected;
    button(
        text(answer.label.clone())
            .size(FILTER_SIZE)
            .line_height(LineHeight::Absolute(Pixels(FILTER_LINE)))
            .font(FONT_SANS_MEDIUM)
            .wrapping(text::Wrapping::WordOrGlyph),
    )
    .width(Fill)
    .padding(FILTER_PADDING)
    .style(move |theme: &Theme, status| {
        let colors = theme.colors();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: (selected || hovered).then(|| colors.background_modifier_hover.into()),
            text_color: if selected {
                colors.text_primary
            } else {
                colors.text_secondary
            },
            border: border::rounded(theme.tokens().radii.md),
            ..button::Style::default()
        }
    })
    .on_press(Message::Select(answer.id))
    .into()
}
