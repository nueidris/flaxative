//! "Create a poll" (`fork:fluxer_app/src/features/messaging/components/modals/poll/`:
//! `CreatePollModal.tsx`, `PollForm.{tsx,module.css}`, `usePollDraft.ts`), opened from the
//! composer's plus menu.
//!
//! The form is the composer's view state ([`Form`]). "Post" sends [`UserAction::SendPoll`] with
//! what [`prepare_poll`] makes of it and closes the modal; while the channel does not take a poll
//! from the user ([`poll_block`]: slowmode, a permission lost) it waits, and nothing typed is
//! lost.
//!
//! The question is text (including any emoji the user types); each answer may have an emoji.

use flaxative_core::chat::{EmojiRef, poll_block, polls};
use flaxative_core::chat::polls::{
    DURATION_PRESETS, PollError, PollPrivacy, duration_label, poll_limits, prepare_poll,
};
use flaxative_core::{App, UserAction};
use fluxer_proto::models::{PollCreate, PollCreateAnswer, PollMedia, PollQuestion};
use fluxer_proto::{ChannelType, PollResultsVisibility, Snowflake};
use iced::widget::{Column, button as iced_button, column, container, row, scrollable, svg, text};
use iced::{Center, Color, Fill, Length, Padding, Pixels, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::widgets::form::{self, Choice};
use crate::widgets::message_content::poll::{privacy_line, small};
use crate::widgets::{button, modal, text_input};

pub const TITLE: &str = "Create a poll";
pub const QUESTION: &str = "Question";
pub const QUESTION_PLACEHOLDER: &str = "What do you want to ask?";
pub const ADD_ANSWER: &str = "Add answer";
pub const POST: &str = "Post";
pub const MORE_OPTIONS: &str = "More options";
pub const MULTIPLE: &str = "Allow multiple answers";
const NOTE: &str = "You can't change these after posting.";

/// How many answers an empty form has.
const FIRST_ANSWERS: usize = 2;
/// `.form { gap: 1.25rem }`, `.answers { gap: 0.5rem }`, `.settings { gap: 1rem }`.
const GAP: f32 = 20.0;
const ANSWERS_GAP: f32 = 8.0;
const SETTINGS_GAP: f32 = 16.0;
/// `.removeButton`: 2rem around an 18 px icon.
const REMOVE_SIZE: f32 = 32.0;
const REMOVE_ICON: f32 = 18.0;
const LABEL_SIZE: f32 = 14.0;
const LABEL_LINE: f32 = 20.0;
const NOTE_SIZE: f32 = 12.0;
const NOTE_LINE: f32 = 16.0;
const CARET: f32 = 14.0;
/// The form scrolls past this height, with this room for its scrollbar.
const MAX_HEIGHT: f32 = 480.0;
const SCROLLBAR: f32 = 12.0;
const FIELD_WIDTH: f32 = modal::SMALL - 2.0 * modal::CONTENT_PADDING - SCROLLBAR;

/// What has been filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    question: String,
    answers: Vec<String>,
    answer_emojis: Vec<Option<EmojiRef>>,
    /// `None`: the default.
    duration: Option<u16>,
    anonymous: bool,
    /// `None`: the default, which depends on `anonymous`.
    visibility: Option<PollResultsVisibility>,
    multiple: bool,
    more_options: bool,
    error: Option<PollError>,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            question: String::new(),
            answers: vec![String::new(); FIRST_ANSWERS],
            answer_emojis: vec![None; FIRST_ANSWERS],
            duration: None,
            anonymous: false,
            visibility: None,
            multiple: false,
            more_options: false,
            error: None,
        }
    }
}

impl Form {
    /// Adds the selected emoji to the question, which the wire API keeps as text.
    pub fn pick_question_emoji(&mut self, emoji: &EmojiRef, max: usize) {
        let insertion = match emoji {
            EmojiRef::Unicode(value) => value.clone(),
            EmojiRef::Custom { id, name, animated } => format!(
                "<{}:{name}:{id}>",
                if *animated { "a" } else { "" }
            ),
        };
        if self.question.chars().count() + insertion.chars().count() <= max {
            self.question.push_str(&insertion);
        }
        self.error = self.error.filter(|error| *error != PollError::NoQuestion);
    }

    /// Sets or clears one answer's optional emoji.
    pub fn pick_answer_emoji(&mut self, index: usize, emoji: Option<EmojiRef>) {
        if let Some(field) = self.answer_emojis.get_mut(index) {
            *field = emoji;
        }
    }
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollCreateModel {
    pub question: String,
    pub max_question: usize,
    pub answers: Vec<String>,
    pub answer_emojis: Vec<Option<EmojiRef>>,
    pub max_answer: usize,
    pub can_add: bool,
    pub can_remove: bool,
    /// The durations offered, in hours.
    pub durations: Vec<u16>,
    pub duration: u16,
    /// `None` where a poll cannot be anonymous.
    pub anonymous: Option<bool>,
    pub privacy: Option<(PollPrivacy, &'static str)>,
    pub visibility: PollResultsVisibility,
    pub multiple: bool,
    pub more_options: bool,
    /// The chosen options in words, beside "More options".
    pub summary: String,
    pub error: Option<PollError>,
    pub can_post: bool,
}

/// What `form` shows for a poll in `channel`.
#[must_use]
pub fn model(app: &App, channel: Snowflake, form: &Form) -> PollCreateModel {
    let limits = poll_limits(app, channel);
    let record = app.channels.by_id.get(&channel);
    let kind = record.map(|channel| channel.r#type);
    let can_be_anonymous = record.is_some_and(|channel| channel.guild_id.is_some());
    let anonymous = can_be_anonymous && form.anonymous;
    let visibility = form.visibility.unwrap_or(if anonymous {
        PollResultsVisibility::AfterEnd
    } else {
        PollResultsVisibility::Always
    });
    let mut durations: Vec<u16> = DURATION_PRESETS
        .into_iter()
        .filter(|hours| u32::from(*hours) <= limits.max_poll_hours)
        .collect();
    if durations.is_empty() {
        durations.push(DURATION_PRESETS[0]);
    }
    let duration = form
        .duration
        .into_iter()
        .chain([PollCreate::DEFAULT_DURATION_HOURS])
        .find(|hours| durations.contains(hours))
        .unwrap_or(durations[durations.len() - 1]);
    let privacy = if !anonymous {
        Some(PollPrivacy::Public)
    } else {
        Some(if polls::moderators_see_votes(app, channel) {
            PollPrivacy::Moderators
        } else {
            PollPrivacy::Anonymous
        })
    };
    let group_dm = kind == Some(ChannelType::GroupDm);
    let results = match visibility {
        PollResultsVisibility::Always => "Results always shown",
        PollResultsVisibility::AfterVoting => "Results shown after voting",
        PollResultsVisibility::AfterEnd | PollResultsVisibility::Unknown(_) => {
            "Results shown when the poll ends"
        }
    };
    PollCreateModel {
        question: form.question.clone(),
        max_question: limits.max_poll_question as usize,
        answers: form.answers.clone(),
        answer_emojis: form.answer_emojis.clone(),
        max_answer: limits.max_poll_answer as usize,
        can_add: form.answers.len() < limits.max_poll_answers as usize,
        can_remove: form.answers.len() > 1,
        durations,
        duration,
        anonymous: can_be_anonymous.then_some(anonymous),
        privacy: privacy.map(|privacy| (privacy, privacy.text(visibility, false, group_dm))),
        visibility,
        multiple: form.multiple,
        more_options: form.more_options,
        summary: if form.multiple {
            format!("{results}, multiple answers allowed")
        } else {
            results.to_owned()
        },
        error: form.error,
        can_post: poll_block(app, channel).is_none(),
    }
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Question(String),
    PickQuestionEmoji,
    Answer(usize, String),
    AnswerEmoji(usize, Option<EmojiRef>),
    PickAnswerEmoji(usize),
    AddAnswer,
    RemoveAnswer(usize),
    Duration(u16),
    Anonymous(bool),
    Visibility(PollResultsVisibility),
    Multiple(bool),
    /// Unfold or fold "More options".
    MoreOptions,
    Post,
    /// "Cancel", the X, the backdrop, Escape.
    Close,
}

/// Applies `message` to the open form of `channel` and says what the store is told.
pub fn update(
    form: &mut Option<Form>,
    message: Message,
    app: &App,
    channel: Snowflake,
) -> Vec<UserAction> {
    let Some(open) = form else {
        return Vec::new();
    };
    let limits = poll_limits(app, channel);
    let within = |text: String, max: u32| text.chars().take(max as usize).collect();
    match message {
        Message::Question(question) => {
            open.question = within(question, limits.max_poll_question);
            open.error = open.error.filter(|error| *error != PollError::NoQuestion);
        }
        Message::PickQuestionEmoji | Message::PickAnswerEmoji(_) => {}
        Message::Answer(index, answer) => {
            if let Some(field) = open.answers.get_mut(index) {
                *field = within(answer, limits.max_poll_answer);
                open.error = open.error.filter(|error| *error != PollError::NoAnswers);
            }
        }
        Message::AnswerEmoji(index, emoji) => {
            if let Some(field) = open.answer_emojis.get_mut(index) {
                *field = emoji;
            }
        }
        Message::AddAnswer => {
            if open.answers.len() < limits.max_poll_answers as usize {
                open.answers.push(String::new());
                open.answer_emojis.push(None);
            }
        }
        Message::RemoveAnswer(index) => {
            if open.answers.len() > 1 && index < open.answers.len() {
                open.answers.remove(index);
                open.answer_emojis.remove(index);
            }
        }
        Message::Duration(hours) => open.duration = Some(hours),
        Message::Anonymous(anonymous) => open.anonymous = anonymous,
        Message::Visibility(visibility) => open.visibility = Some(visibility),
        Message::Multiple(multiple) => open.multiple = multiple,
        Message::MoreOptions => open.more_options = !open.more_options,
        Message::Close => *form = None,
        Message::Post => {
            let model = model(app, channel, open);
            if !model.can_post {
                return Vec::new();
            }
            match prepare_poll(&request(model), &limits) {
                Ok(poll) => {
                    *form = None;
                    return vec![UserAction::SendPoll {
                        channel_id: channel,
                        poll: Box::new(poll),
                    }];
                }
                Err(error) => open.error = Some(error),
            }
        }
    }
    Vec::new()
}

fn request(model: PollCreateModel) -> PollCreate {
    PollCreate {
        question: PollQuestion {
            text: model.question,
        },
        answers: model
            .answers
            .into_iter()
            .zip(model.answer_emojis)
            .map(|(text, emoji)| PollCreateAnswer {
                poll_media: PollMedia {
                    text,
                    emoji: emoji.map(|emoji| emoji.reaction_emoji()),
                },
            })
            .collect(),
        duration: model.duration,
        allow_multiselect: model.multiple,
        anonymous_voting: model.anonymous.unwrap_or(false),
        results_visibility: model.visibility,
    }
}

/// `base` with the modal of `model` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &PollCreateModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, view(model).map(wrap), close)
}

/// The card.
pub fn view<'a>(model: &PollCreateModel) -> Element<'a, Message> {
    let error = |shown: PollError| {
        model
            .error
            .filter(|error| *error == shown)
            .map(|error| text_input::error_text(error.text().to_owned()))
    };
    let question = Column::new()
        .push(
            text_input::multiline(&model.question, model.max_question, Message::Question)
                .label(QUESTION)
                .placeholder(QUESTION_PLACEHOLDER)
                .min_rows(1),
        )
        .push(note(format!(
            "{} / {}",
            model.question.chars().count(),
            model.max_question
        )))
        .push(small(button::secondary, "Add emoji").on_press(Message::PickQuestionEmoji))
        .push(error(PollError::NoQuestion))
        .spacing(ANSWERS_GAP);
    let answers = model
        .answers
        .iter()
        .enumerate()
        .map(|(index, answer)| {
            answer_row(
                index,
                answer,
                model.answer_emojis.get(index).and_then(Option::as_ref),
                model.max_answer,
                model.can_remove,
            )
        });
    let answers = column![label("Answers")]
        .extend(answers)
        .push(error(PollError::NoAnswers))
        .push(
            model
                .can_add
                .then(|| small(button::secondary, ADD_ANSWER).on_press(Message::AddAnswer)),
        )
        .spacing(ANSWERS_GAP);
    let durations: Vec<Choice<u16>> = model
        .durations
        .iter()
        .map(|hours| Choice::new(*hours, duration_label(*hours)))
        .collect();
    let duration = column![
        label("Duration"),
        form::dropdown(&durations, &model.duration, FIELD_WIDTH, Message::Duration),
    ]
    .spacing(ANSWERS_GAP);
    let votes = Column::new()
        .push(model.anonymous.map(|_| label("Votes")))
        .push(model.anonymous.map(|anonymous| {
            form::radio_group(
                &[(false, "Public", None), (true, "Anonymous", None)],
                Some(anonymous),
                Message::Anonymous,
            )
        }))
        .push(
            model
                .privacy
                .map(|(privacy, line)| privacy_line(privacy, line, tertiary)),
        )
        .spacing(ANSWERS_GAP);
    let fields = column![question, answers, duration, votes, more_options(model)]
        .push(model.more_options.then(|| options(model)))
        .push(note(NOTE.to_owned()))
        .push(error(PollError::OverLimit))
        .spacing(GAP);
    let body = container(
        scrollable(container(fields).padding(Padding::ZERO.right(SCROLLBAR)))
            .width(Fill)
            .height(Length::Shrink),
    )
    .max_height(MAX_HEIGHT);
    let post = button::primary(POST).on_press_maybe(model.can_post.then_some(Message::Post));
    modal::card(
        TITLE,
        Some(Message::Close),
        body.into(),
        vec![
            button::secondary("Cancel").on_press(Message::Close).into(),
            post.into(),
        ],
        modal::SMALL,
    )
}

fn tertiary(theme: &Theme) -> Color {
    theme.colors().text_tertiary
}

fn label<'a>(content: &'static str) -> Element<'a, Message> {
    text(content)
        .size(LABEL_SIZE)
        .line_height(Pixels(LABEL_LINE))
        .font(FONT_SANS_SEMIBOLD)
        .into()
}

fn note<'a>(content: String) -> Element<'a, Message> {
    text(content)
        .size(NOTE_SIZE)
        .line_height(Pixels(NOTE_LINE))
        .style(|theme: &Theme| text::Style {
            color: Some(tertiary(theme)),
        })
        .into()
}

fn answer_row<'a>(
    index: usize,
    answer: &str,
    emoji: Option<&EmojiRef>,
    max_answer: usize,
    can_remove: bool,
) -> Element<'a, Message> {
    let input = text_input::input(&format!("Answer {}", index + 1), answer)
        .on_input(move |answer| Message::Answer(index, answer));
    let emoji_button = small(
        button::secondary,
        if emoji.is_some() { "Change emoji" } else { "Add emoji" },
    )
    .on_press(Message::PickAnswerEmoji(index));
    let remove_emoji = emoji.map(|_| {
        small(button::secondary, "Remove emoji").on_press(Message::AnswerEmoji(index, None))
    });
    let emoji_label: Option<Element<'a, Message>> = emoji.map(|emoji| match emoji {
        EmojiRef::Unicode(value) => text(value.clone()).into(),
        EmojiRef::Custom { name, .. } => text(format!(":{name}:")).into(),
    });
    let remove = can_remove.then(|| {
        iced_button(
            container(
                svg(icons::svg(IconName::X))
                    .width(REMOVE_ICON)
                    .height(REMOVE_ICON)
                    .style(|theme: &Theme, status| svg::Style {
                        color: Some(match status {
                            svg::Status::Hovered => theme.colors().status_danger,
                            svg::Status::Idle => tertiary(theme),
                        }),
                    }),
            )
            .center(Fill),
        )
        .width(REMOVE_SIZE)
        .height(REMOVE_SIZE)
        .padding(0)
        .style(|theme: &Theme, status| iced_button::Style {
            background: matches!(
                status,
                iced_button::Status::Hovered | iced_button::Status::Pressed
            )
            .then(|| theme.colors().background_modifier_hover.into()),
            border: border::rounded(theme.tokens().radii.md),
            ..iced_button::Style::default()
        })
        .on_press(Message::RemoveAnswer(index))
    });
    column![
        row![emoji_button]
            .push(emoji_label)
            .push(input)
            .push(remove_emoji)
            .push(remove)
            .spacing(ANSWERS_GAP)
            .align_y(Center),
        note(format!("{} / {max_answer}", answer.chars().count()))
    ]
        .spacing(2.0)
        .into()
}

/// The header that unfolds the options, with what they are set to.
fn more_options<'a>(model: &PollCreateModel) -> Element<'a, Message> {
    let caret = if model.more_options {
        IconName::CaretDown
    } else {
        IconName::CaretRight
    };
    let caret = svg(icons::svg(caret))
        .width(CARET)
        .height(CARET)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(tertiary(theme)),
        });
    let texts = column![label(MORE_OPTIONS), note(model.summary.clone())].width(Fill);
    iced_button(row![texts, caret].spacing(ANSWERS_GAP).align_y(Center))
        .width(Fill)
        .padding(0)
        .style(|theme: &Theme, _| iced_button::Style {
            text_color: theme.colors().text_primary,
            ..iced_button::Style::default()
        })
        .on_press(Message::MoreOptions)
        .into()
}

fn options<'a>(model: &PollCreateModel) -> Element<'a, Message> {
    let results = form::radio_group(
        &[
            (
                PollResultsVisibility::Always,
                "Always",
                Some("Everyone can see the counts while the poll is open."),
            ),
            (
                PollResultsVisibility::AfterVoting,
                "After voting",
                Some("People see the counts once they vote."),
            ),
            (
                PollResultsVisibility::AfterEnd,
                "When the poll ends",
                Some("Counts stay hidden until the poll ends."),
            ),
        ],
        Some(model.visibility),
        Message::Visibility,
    );
    column![
        column![label("Show results"), results].spacing(ANSWERS_GAP),
        form::switch_row(MULTIPLE, model.multiple, Message::Multiple),
    ]
    .spacing(SETTINGS_GAP)
    .into()
}
