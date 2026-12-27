//! A message's poll and the card of a poll's result
//! (`fork:fluxer_app/src/features/channel/components/Poll.tsx`, `PollResultMessage.tsx` and their
//! `.module.css`). What they say comes from [`poll_model`](flaxative_core::chat::poll_model) and
//! [`PollResultModel`]; only the choice before voting and "Show results" are kept here, in
//! [`Local`].
//!
//! The client has no trophy, chart or shield-with-check icon: a crown marks the winner, a plain
//! shield the polls whose votes moderators see.

use std::collections::BTreeSet;
use std::time::Duration;

use flaxative_core::UserAction;
use flaxative_core::chat::EmojiRef;
use flaxative_core::chat::polls::{
    PollAnswerModel, PollModel, PollPrivacy, PollResultModel, plain_text, vote_count,
};
use flaxative_core::selectors::settings_pages;
use flaxative_core::time::format;
use fluxer_markdown_parser::Node;
use fluxer_proto::{Message as ProtoMessage, Snowflake};
use iced::font::Weight;
use iced::widget::text::LineHeight;
use iced::widget::tooltip::Position;
use iced::widget::{Column, Row, Stack, button, container, row, space, svg, text};
use iced::{
    Center, Color, Element as IcedElement, Fill, FillPortion, Font, Padding, Pixels, Right, border,
};

use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS, FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette::{self, ThemeId, mix};
use crate::widgets::button::{primary, secondary};
use crate::widgets::emoji_text::one_line;
use crate::widgets::inline_flow::measure_text;
use crate::widgets::message_content::reactions;
use crate::widgets::message_row::{self, RowCtx};
use crate::widgets::rich_text::{self, RenderCtx, parse_message};
use crate::widgets::tooltip::tooltip_for;

/// `.poll { max-inline-size: 28rem; margin-block: 0.25rem; padding: 1rem; gap: 0.75rem }`.
const MAX_WIDTH: f32 = 448.0;
const MARGIN: f32 = 4.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 12.0;
const HEADER_GAP: f32 = 4.0;
const PRIVACY_SIZE: f32 = 12.0;
const PRIVACY_LINE: f32 = 15.0;
const PRIVACY_ICON: f32 = 14.0;
const PRIVACY_GAP: f32 = 6.0;
const QUESTION_SIZE: f32 = 16.0;
const QUESTION_LINE: f32 = 22.0;
/// `.hint`, `.footerMeta`.
const META_SIZE: f32 = 14.0;
const META_LINE: f32 = 17.5;
const META_GAP: f32 = 6.0;
const SEPARATOR: f32 = 4.0;
const ROW_GAP: f32 = 8.0;
/// `.choiceRow, .resultRow { min-block-size: 3rem }`, their padding with the border.
const ROW_HEIGHT: f32 = 48.0;
const ROW_PADDING: Padding = Padding {
    top: 11.0,
    right: 15.0,
    bottom: 11.0,
    left: 15.0,
};
const ROW_INNER_GAP: f32 = 12.0;
const ANSWER_SIZE: f32 = 15.0;
const ANSWER_LINE: f32 = 18.75;
const VOTES_SIZE: f32 = 13.0;
const PERCENT_WIDTH: f32 = 44.0;
const STATS_GAP: f32 = 8.0;
const WINNER_ICON: f32 = 14.0;
const MARK: f32 = 18.0;
const MARK_ICON: f32 = 12.0;
const MARK_RING: f32 = 1.5;
/// `.button.small`.
const BUTTON_HEIGHT: f32 = 34.0;
const BUTTON_PADDING: [f32; 2] = [6.0, 10.0];
const BUTTON_MIN_WIDTH: f32 = 56.0;
const BUTTON_LABEL: f32 = 13.0;
const STATUS_TOOLTIP_DELAY: Duration = Duration::from_millis(750);
/// `PollResultMessage.module.css`: `.card`, `.subtitle`.
const RESULT_PADDING: [f32; 2] = [12.0, 16.0];
const SUBTITLE_LINE: f32 = 16.25;

/// What the user is doing on a poll's card, before the store hears of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Local {
    picked: Vec<u32>,
    previewing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// An answer was picked, or taken back.
    Toggle(u32),
    Vote,
    RemoveVote,
    /// "Show results" (`true`) or "Go back".
    Preview(bool),
    /// Who voted for this answer.
    Voters(u32),
    /// Something in the question's text.
    Question(rich_text::Message),
    /// "View poll" of a result: the poll it is about. The caller's too.
    ViewPoll {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// Something in the text of a result, where links and spoilers do nothing.
    Inert,
}

/// Applies `message`, and returns what the store is asked for. A question's events are the
/// caller's.
pub fn update(
    local: &mut Local,
    message: &Message,
    model: &PollModel,
    (channel_id, message_id): (Snowflake, Snowflake),
) -> Option<UserAction> {
    let vote = |answers| UserAction::VotePoll {
        channel_id,
        message_id,
        answers,
    };
    let choosing = model.can_vote && !model.voted;
    match message {
        Message::Toggle(answer) if choosing => {
            if let Some(index) = local.picked.iter().position(|picked| picked == answer) {
                local.picked.remove(index);
            } else {
                if !model.multiple {
                    local.picked.clear();
                }
                local.picked.push(*answer);
            }
            None
        }
        Message::Vote if choosing && !local.picked.is_empty() => {
            Some(vote(std::mem::take(local).picked))
        }
        Message::RemoveVote if model.can_vote && model.voted => {
            *local = Local::default();
            Some(vote(Vec::new()))
        }
        Message::Preview(previewing) => {
            local.previewing = *previewing;
            None
        }
        Message::Voters(answer) if model.can_see_voters => Some(UserAction::OpenPollVoters {
            channel_id,
            message_id,
            answer: *answer,
        }),
        _ => None,
    }
}

/// The colours of the card (`--poll-*`), as the theme mixes them.
struct Shades {
    card: Color,
    row: Color,
    row_hover: Color,
    row_pressed: Color,
    bar: Color,
    winner_bar: Color,
    selected: Color,
    selected_hover: Color,
    selected_border: Color,
    mine_bar: Color,
    mark: Color,
    on_mark: Color,
    ring: Color,
    meta: Color,
    /// The vote counts, and the percents of a closed poll's losing answers.
    quiet: Color,
}

impl Shades {
    fn of(theme: &Theme) -> Self {
        let colors = theme.colors();
        let ink = colors.text_primary;
        if palette::is_light(theme) {
            let row = colors.background_primary;
            let accent = colors.brand_primary;
            return Self {
                card: colors.background_secondary,
                row,
                row_hover: mix(row, ink, 4.0),
                row_pressed: mix(row, ink, 7.0),
                bar: mix(row, ink, 30.0),
                winner_bar: mix(row, ink, 36.0),
                selected: mix(row, accent, 6.0),
                selected_hover: mix(row, accent, 8.0),
                selected_border: mix(row, accent, 55.0),
                mine_bar: mix(row, accent, 38.0),
                mark: mix(row, accent, 80.0),
                on_mark: colors.text_on_brand_primary,
                ring: colors.text_tertiary_muted,
                meta: colors.text_primary_muted,
                quiet: colors.text_secondary,
            };
        }
        let card = colors.background_secondary_alt;
        let row = if theme.id() == ThemeId::Coal {
            mix(card, ink, 5.0)
        } else {
            colors.background_tertiary
        };
        let accent = colors.brand_primary_light;
        Self {
            card,
            row,
            row_hover: mix(row, ink, 5.0),
            row_pressed: mix(row, ink, 8.0),
            bar: mix(row, ink, 26.0),
            winner_bar: mix(row, ink, 32.0),
            selected: mix(row, accent, 10.0),
            selected_hover: mix(row, accent, 13.0),
            selected_border: mix(row, accent, 55.0),
            mine_bar: mix(row, accent, 42.0),
            mark: accent,
            on_mark: card,
            ring: colors.text_tertiary_muted,
            meta: colors.text_tertiary,
            quiet: colors.text_primary_muted,
        }
    }
}

fn label<'a>(
    content: String,
    (size, line): (f32, f32),
    font: Font,
    color: fn(&Theme) -> Color,
) -> text::Text<'a, Theme> {
    text(content)
        .size(size)
        .line_height(LineHeight::Absolute(Pixels(line)))
        .font(font)
        .style(move |theme: &Theme| text::Style {
            color: Some(color(theme)),
        })
}

fn meta_color(theme: &Theme) -> Color {
    Shades::of(theme).meta
}

fn icon<'a, M: 'a>(name: IconName, size: f32, color: fn(&Theme) -> Color) -> Element<'a, M> {
    svg(icons::svg(name))
        .width(size)
        .height(size)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(color(theme)),
        })
        .into()
}

fn parse(content: &str) -> Vec<Node> {
    parse_message(&one_line(plain_text(content)))
}

/// The texts of `message`'s poll or poll's result, parsed: they may name emoji to load.
#[must_use]
pub fn text_nodes(message: &ProtoMessage) -> Vec<Node> {
    if let Some(poll) = &message.poll {
        let answers = poll.answers.iter().map(|answer| &answer.poll_media.text);
        return std::iter::once(&poll.question.text)
            .chain(answers)
            .flat_map(|text| parse(text))
            .collect();
    }
    PollResultModel::of(message).map_or_else(Vec::new, |result| parse(result.title()))
}

/// The emoji beside the answers of `message`'s poll, or its result's winner.
#[must_use]
pub fn emoji_shown(message: &ProtoMessage) -> Vec<EmojiRef> {
    if let Some(poll) = &message.poll {
        return poll
            .answers
            .iter()
            .filter_map(|answer| answer.poll_media.emoji.as_ref())
            .map(reactions::from_reaction)
            .collect();
    }
    PollResultModel::of(message)
        .and_then(|result| result.emoji())
        .into_iter()
        .collect()
}

/// The author's text on its line or lines (`PollText.tsx`), in the colour around it.
fn author_text<'a>(
    content: &str,
    ctx: &RowCtx<'_>,
    (size, line): (f32, f32),
    weight: Weight,
    interactive: bool,
) -> Element<'a, rich_text::Message> {
    let nodes = parse(content);
    let nodes = rich_text::mask_invite_links(ctx.app, &nodes).unwrap_or(nodes);
    let covered = BTreeSet::new();
    message_row::with_render_ctx(ctx, |render| {
        // Spoilers are revealed by their index in the message, which is the question's.
        let render = RenderCtx {
            revealed_spoilers: if interactive {
                render.revealed_spoilers
            } else {
                &covered
            },
            ..*render
        };
        rich_text::rich_text_weighted(&nodes, &render, size, line, weight)
    })
}

fn emoji<'a, M: 'a>(emoji: &EmojiRef, ctx: &RowCtx<'_>) -> Element<'a, M> {
    reactions::emoji_view(
        emoji,
        reactions::EMOJI_SIZE,
        message_row::emoji_images(ctx),
        media::animate_emoji(ctx.app),
    )
}

fn card<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    padding: impl Into<Padding>,
) -> Element<'a, M> {
    let card = container(content)
        .padding(padding)
        .width(Fill)
        .max_width(MAX_WIDTH)
        .style(|theme: &Theme| container::Style {
            background: Some(Shades::of(theme).card.into()),
            text_color: Some(theme.colors().text_primary),
            border: border::rounded(theme.tokens().radii.xl),
            ..container::Style::default()
        });
    container(card).padding([MARGIN, 0.0]).into()
}

/// A `.button.small` as wide as its label.
pub fn small<'a, M: 'a>(
    make: fn(&str) -> button::Button<'a, M, Theme>,
    label: &str,
) -> button::Button<'a, M, Theme> {
    let width = measure_text(label, FONT_SANS_SEMIBOLD, BUTTON_LABEL).ceil() + 1.0;
    make(label)
        .height(BUTTON_HEIGHT)
        .padding(BUTTON_PADDING)
        .width((width + 2.0 * BUTTON_PADDING[1]).max(BUTTON_MIN_WIDTH))
}

/// The poll `model` as `local` has it, with the texts drawn in the message's `ctx`.
pub fn view<'a>(model: &PollModel, local: &Local, ctx: &RowCtx<'_>) -> Element<'a, Message> {
    let results = model.shows_results(local.previewing);
    let any_mine = model.answers.iter().any(|answer| answer.mine);
    let answers = model.answers.iter().map(|answer| {
        if results {
            result_row(answer, model, any_mine, ctx)
        } else {
            choice_row(answer, model, local, ctx)
        }
    });
    card(
        Column::new()
            .spacing(GAP)
            .push(header(model, ctx))
            .push(Column::with_children(answers).spacing(ROW_GAP))
            .push(footer(model, local, ctx)),
        PADDING,
    )
}

/// The line on who sees the votes (`PollPrivacyLine.tsx`).
pub fn privacy_line<'a, M: 'a>(
    privacy: PollPrivacy,
    line: &'static str,
    color: fn(&Theme) -> Color,
) -> Element<'a, M> {
    let name = match privacy {
        PollPrivacy::Public => IconName::Eye,
        PollPrivacy::Moderators => IconName::Shield,
        PollPrivacy::Anonymous => IconName::EyeSlash,
    };
    row![
        icon(name, PRIVACY_ICON, color),
        label(
            line.to_owned(),
            (PRIVACY_SIZE, PRIVACY_LINE),
            FONT_SANS,
            color
        )
        .width(Fill)
    ]
    .spacing(PRIVACY_GAP)
    .into()
}

fn header<'a>(model: &PollModel, ctx: &RowCtx<'_>) -> Element<'a, Message> {
    let question = author_text(
        &model.question,
        ctx,
        (QUESTION_SIZE, QUESTION_LINE),
        Weight::Semibold,
        true,
    );
    let hint = (!model.closed).then(|| {
        let hint = if model.multiple {
            "Select one or more answers"
        } else {
            "Select one answer"
        };
        label(
            hint.to_owned(),
            (META_SIZE, META_LINE),
            FONT_SANS,
            meta_color,
        )
    });
    Column::new()
        .spacing(HEADER_GAP)
        .push(
            model
                .privacy
                .map(|(privacy, line)| privacy_line(privacy, line, meta_color)),
        )
        .push(question.map(Message::Question))
        .push(hint)
        .into()
}

/// `content` in a row at least [`ROW_HEIGHT`] high.
fn answer_row<'a>(content: Row<'a, Message, Theme>) -> Element<'a, Message> {
    row![
        space().height(ROW_HEIGHT - ROW_PADDING.top - ROW_PADDING.bottom),
        content.spacing(ROW_INNER_GAP).align_y(Center).width(Fill)
    ]
    .align_y(Center)
    .into()
}

fn choice_row<'a>(
    answer: &PollAnswerModel,
    model: &PollModel,
    local: &Local,
    ctx: &RowCtx<'_>,
) -> Element<'a, Message> {
    let choosing = model.can_vote && !model.voted;
    let selected = answer.mine || (choosing && local.picked.contains(&answer.id));
    let toggle = Message::Toggle(answer.id);
    let on_text = toggle.clone();
    let content = author_text(
        &answer.text,
        ctx,
        (ANSWER_SIZE, ANSWER_LINE),
        Weight::Medium,
        false,
    )
    .map(move |_| on_text.clone());
    let content = Row::new()
        .push(answer.emoji.as_ref().map(|name| emoji(name, ctx)))
        .push(container(content).width(Fill))
        .push(mark(selected, choosing, model.multiple));
    button(answer_row(content))
        .width(Fill)
        .padding(ROW_PADDING)
        .on_press_maybe(choosing.then_some(toggle))
        .style(move |theme: &Theme, status| {
            let shades = Shades::of(theme);
            let background = match (selected, status) {
                (true, button::Status::Hovered | button::Status::Pressed) => shades.selected_hover,
                (true, _) => shades.selected,
                (false, button::Status::Hovered) => shades.row_hover,
                (false, button::Status::Pressed) => shades.row_pressed,
                (false, _) => shades.row,
            };
            let colors = theme.colors();
            button::Style {
                background: Some(background.into()),
                text_color: if choosing {
                    colors.text_primary
                } else {
                    colors.text_secondary
                },
                border: border::rounded(theme.tokens().radii.lg)
                    .width(1)
                    .color(if selected {
                        shades.selected_border
                    } else {
                        Color::TRANSPARENT
                    }),
                ..button::Style::default()
            }
        })
        .into()
}

/// The radio (`multiple`: check) mark of a choice, or "Your vote" when it is a result's.
fn mark<'a>(checked: bool, enabled: bool, multiple: bool) -> Element<'a, Message> {
    let check = checked.then(|| {
        icon::<Message>(IconName::Check, MARK_ICON, |theme| {
            Shades::of(theme).on_mark
        })
    });
    container(check.unwrap_or_else(|| space().into()))
        .center(MARK)
        .style(move |theme: &Theme| {
            let shades = Shades::of(theme);
            let radius = if multiple {
                theme.tokens().radii.sm
            } else {
                MARK / 2.0
            };
            let border = border::rounded(radius);
            if checked {
                return container::Style {
                    background: Some(shades.mark.into()),
                    border,
                    ..container::Style::default()
                };
            }
            container::Style {
                border: border.width(MARK_RING).color(if enabled {
                    shades.ring
                } else {
                    mix(shades.row, shades.ring, 50.0)
                }),
                ..container::Style::default()
            }
        })
        .into()
}

fn result_row<'a>(
    answer: &PollAnswerModel,
    model: &PollModel,
    any_mine: bool,
    ctx: &RowCtx<'_>,
) -> Element<'a, Message> {
    let (mine, winner) = (answer.mine, answer.winner);
    let weight = if winner {
        Weight::Semibold
    } else {
        Weight::Medium
    };
    let content = author_text(&answer.text, ctx, (ANSWER_SIZE, ANSWER_LINE), weight, false)
        .map(|_| Message::Inert);

    let votes = votes_label(
        answer.count,
        (VOTES_SIZE, ANSWER_LINE),
        FONT_SANS_MEDIUM,
        |theme| Shades::of(theme).quiet,
        (model.can_see_voters && answer.count > 0).then_some(answer.id),
    );
    let lost = model.closed && !winner;
    let percent = text(format!("{}%", answer.percent))
        .size(ANSWER_SIZE)
        .line_height(LineHeight::Absolute(Pixels(ANSWER_LINE)))
        .font(if lost {
            FONT_SANS_SEMIBOLD
        } else {
            FONT_SANS_BOLD
        })
        .style(move |theme: &Theme| text::Style {
            color: Some(if lost {
                Shades::of(theme).quiet
            } else {
                theme.colors().text_primary
            }),
        });
    let trophy = winner.then(|| {
        let title = if model.tied() {
            "Tied for most votes"
        } else {
            "Winning answer"
        };
        tooltip_for(winner_icon(WINNER_ICON), title, Position::Top)
    });
    let stats = Row::new()
        .spacing(STATS_GAP)
        .align_y(Center)
        .push(trophy)
        .push(votes)
        .push(container(percent).width(PERCENT_WIDTH).align_x(Right));

    let own: Option<Element<'a, Message>> = if mine {
        Some(tooltip_for(mark(true, false, false), "Your vote", Position::Top).into())
    } else {
        any_mine.then(|| space().width(MARK).into())
    };
    let content = Row::new()
        .push(answer.emoji.as_ref().map(|name| emoji(name, ctx)))
        .push(container(content).width(Fill))
        .push(stats)
        .push(own);
    let row = container(answer_row(content))
        .width(Fill)
        .padding(ROW_PADDING);
    container(
        Stack::new()
            .push(row)
            .push_under(fill(answer.percent, mine, winner)),
    )
    .style(move |theme: &Theme| {
        let shades = Shades::of(theme);
        let border = border::rounded(theme.tokens().radii.lg);
        container::Style {
            background: Some(if mine { shades.selected } else { shades.row }.into()),
            border: if mine {
                border.width(1).color(shades.selected_border)
            } else {
                border
            },
            ..container::Style::default()
        }
    })
    .into()
}

/// `.resultFill`: the bar behind a result, `percent` of the row wide.
fn fill<'a>(percent: u8, mine: bool, winner: bool) -> Element<'a, Message> {
    let percent = u16::from(percent.min(100));
    if percent == 0 {
        return space().into();
    }
    let bar = container(space().width(Fill).height(Fill))
        .width(FillPortion(percent))
        .height(Fill)
        .style(move |theme: &Theme| {
            let shades = Shades::of(theme);
            let radius = theme.tokens().radii.lg;
            container::Style {
                background: Some(
                    if mine {
                        shades.mine_bar
                    } else if winner {
                        shades.winner_bar
                    } else {
                        shades.bar
                    }
                    .into(),
                ),
                border: border::rounded(if percent == 100 {
                    border::radius(radius)
                } else {
                    border::left(radius)
                }),
                ..container::Style::default()
            }
        });
    let mut line = row![bar].width(Fill).height(Fill);
    if percent < 100 {
        line = line.push(space().width(FillPortion(100 - percent)));
    }
    line.into()
}

fn winner_icon<'a, M: 'a>(size: f32) -> Element<'a, M> {
    icon(IconName::Crown, size, |theme| theme.colors().text_secondary)
}

/// "3 votes", opening the voters of an answer when there is one to open.
fn votes_label<'a>(
    count: u32,
    size: (f32, f32),
    font: Font,
    color: fn(&Theme) -> Color,
    voters: Option<u32>,
) -> Element<'a, Message> {
    let votes = vote_count(count);
    let Some(answer) = voters else {
        return label(votes, size, font, color)
            .wrapping(text::Wrapping::None)
            .into();
    };
    button(
        text(votes)
            .size(size.0)
            .line_height(LineHeight::Absolute(Pixels(size.1)))
            .font(font)
            .wrapping(text::Wrapping::None),
    )
    .padding(0)
    .style(move |theme: &Theme, status| button::Style {
        background: None,
        text_color: match status {
            button::Status::Hovered | button::Status::Pressed => theme.colors().text_primary,
            button::Status::Active | button::Status::Disabled => color(theme),
        },
        ..button::Style::default()
    })
    .on_press(Message::Voters(answer))
    .into()
}

fn footer<'a>(model: &PollModel, local: &Local, ctx: &RowCtx<'_>) -> Element<'a, Message> {
    let meta_size = (META_SIZE, META_LINE);
    let first_voted = model.answers.iter().find(|answer| answer.count > 0);
    let total = votes_label(
        model.total,
        meta_size,
        FONT_SANS,
        meta_color,
        first_voted
            .filter(|_| model.can_see_voters)
            .map(|answer| answer.id),
    );
    let expiry = model.expiry.as_offset_date_time();
    let when = format!(
        "{} {} {}",
        if model.closed { "Closed" } else { "Closes" },
        format::day_label(expiry, ctx.utc_offset),
        format::time(
            expiry,
            ctx.utc_offset,
            settings_pages::time_settings(ctx.app)
        ),
    );
    let status = tooltip_for(
        label(model.status.clone(), meta_size, FONT_SANS, meta_color)
            .wrapping(text::Wrapping::None),
        &when,
        Position::Top,
    )
    .delay(STATUS_TOOLTIP_DELAY);
    let separator = container(space())
        .width(SEPARATOR)
        .height(SEPARATOR)
        .style(|theme: &Theme| container::Style {
            background: Some(meta_color(theme).scale_alpha(0.6).into()),
            border: border::rounded(SEPARATOR / 2.0),
            ..container::Style::default()
        });
    let meta = IcedElement::from(
        row![total, separator, status]
            .spacing(META_GAP)
            .align_y(Center)
            .wrap(),
    );
    let line = Row::new()
        .spacing(GAP)
        .align_y(Center)
        .push(container(meta).width(Fill))
        .push(model.can_vote.then(|| actions(model, local)));
    let waiting = model
        .waiting
        .map(|waiting| label(waiting.to_owned(), meta_size, FONT_SANS, meta_color));
    Column::new()
        .spacing(ROW_GAP)
        .push(waiting)
        .push(line)
        .into()
}

fn actions<'a>(model: &PollModel, local: &Local) -> Row<'a, Message, Theme> {
    let actions = Row::new().spacing(ROW_GAP);
    if model.voted {
        return actions.push(small(secondary, "Remove vote").on_press(Message::RemoveVote));
    }
    let previewing = local.previewing && model.can_preview;
    let preview = model.can_preview.then(|| {
        let label = if previewing {
            "Go back"
        } else {
            "Show results"
        };
        small(secondary, label).on_press(Message::Preview(!previewing))
    });
    let vote = (!previewing).then(|| {
        small(primary, "Vote")
            .on_press_maybe((!local.picked.is_empty()).then_some(Message::Vote))
            .style(vote_style)
    });
    actions.push(preview).push(vote)
}

/// `.voteButton`.
fn vote_style(theme: &Theme, status: button::Status) -> button::Style {
    let shades = Shades::of(theme);
    let ink = theme.colors().text_primary;
    let (background, text_color) = match status {
        button::Status::Active => (shades.mark, shades.on_mark),
        button::Status::Hovered => (mix(ink, shades.mark, 90.0), shades.on_mark),
        button::Status::Pressed => (mix(ink, shades.mark, 82.0), shades.on_mark),
        button::Status::Disabled => (shades.row, shades.meta),
    };
    button::Style {
        background: Some(background.into()),
        text_color,
        border: border::rounded(theme.tokens().radii.lg),
        ..button::Style::default()
    }
}

/// The card under "{user}'s poll {question} has closed."; `None` for other messages. "View
/// poll" is there when the message says which poll it is.
pub fn result_view<'a>(message: &ProtoMessage, ctx: &RowCtx<'_>) -> Option<Element<'a, Message>> {
    let model = PollResultModel::of(message)?;
    let picture = match model.emoji() {
        Some(name) => Some(emoji(&name, ctx)),
        None => (model.total > 0).then(|| winner_icon(reactions::EMOJI_SIZE)),
    };
    let title = author_text(
        model.title(),
        ctx,
        (ANSWER_SIZE, ANSWER_LINE),
        Weight::Semibold,
        false,
    );
    let subtitle = model
        .subtitle()
        .map(|subtitle| label(subtitle, (VOTES_SIZE, SUBTITLE_LINE), FONT_SANS, meta_color));
    let body = Column::new()
        .push(title.map(|_| Message::Inert))
        .push(subtitle)
        .width(Fill);
    let jump = message.message_reference.as_ref().and_then(|reference| {
        Some(Message::ViewPoll {
            channel_id: reference.channel_id,
            message_id: reference.message_id?,
        })
    });
    let content = Row::new()
        .spacing(GAP)
        .align_y(Center)
        .push(picture)
        .push(body)
        .push(jump.map(|jump| small(secondary, "View poll").on_press(jump)));
    Some(card(content, RESULT_PADDING))
}

/// About how high the poll or the poll's result of `message` is, 0 without either.
#[must_use]
pub fn estimate_height(message: &ProtoMessage) -> f32 {
    if let Some(poll) = &message.poll {
        let rows = f32::from(u16::try_from(poll.answers.len()).unwrap_or(u16::MAX));
        return 2.0 * (MARGIN + PADDING + GAP + HEADER_GAP)
            + PRIVACY_LINE
            + QUESTION_LINE
            + META_LINE
            + rows * ROW_HEIGHT
            + (rows - 1.0).max(0.0) * ROW_GAP
            + BUTTON_HEIGHT;
    }
    if PollResultModel::of(message).is_some() {
        return 2.0 * (MARGIN + RESULT_PADDING[0]) + ANSWER_LINE + SUBTITLE_LINE;
    }
    0.0
}
