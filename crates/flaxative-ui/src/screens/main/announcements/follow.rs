//! Following an announcement channel (`fork:fluxer_app/src/features/channel/components/channel_header_components/ChannelFollowButton.tsx`,
//! `channel/utils/ChannelFollowUtils.ts`, `channel/components/modals/ChannelFollowModal.{tsx,module.css}`).
//!
//! The header of an announcement channel has "Follow" after the channel's name when the user
//! may add a webhook somewhere ([`shows_button`], the store's
//! [`can_follow`](flaxative_core::selectors::can_follow)). It opens "Follow this channel": a
//! banner with the source community and channel, the title and its line, the "Community"
//! picker, then the "Channel" picker of that community's text channels where the user has
//! MANAGE_WEBHOOKS (the store's [`follow_targets`]), Cancel and "Follow", which sends
//! `UserAction::FollowChannel` and closes the modal.
//!
//! The original's content-warning and age-restriction filters are left out (this client
//! models neither, spec §15), and so is its success modal.

use flaxative_core::selectors::{can_follow, follow_targets};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, UserAction};
use fluxer_proto::{ChannelType, Snowflake};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, button, column, container, row, space, svg, text};
use iced::{Center, Fill, Padding, Pixels, border};

use crate::Element;
use crate::screens::main::acronym;
use crate::screens::main::message_actions::confirm::{self, card_style};
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::tokens::DARK;
use crate::theme::{Theme, palette};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::{button as buttons, modal};

/// `FOLLOW_DESCRIPTOR`: the header button and the modal's button.
pub const FOLLOW: &str = "Follow";
/// `FOLLOW_CHANNEL_DESCRIPTOR`: the header button's accessible name.
pub const FOLLOW_CHANNEL: &str = "Follow channel";
/// `FOLLOW_CHANNEL_TITLE_DESCRIPTOR`.
pub const TITLE: &str = "Follow this channel";
/// The line under the title.
pub const DESCRIPTION: &str = "Choose where its published messages should go. You can unfollow \
                               any time in Community settings → Webhooks.";
/// `SEND_TO_LABEL_DESCRIPTOR`.
pub const COMMUNITY: &str = "Community";
/// `SELECT_CHANNEL_LABEL_DESCRIPTOR`.
pub const CHANNEL: &str = "Channel";
/// `SELECT_A_COMMUNITY_DESCRIPTOR`.
pub const SELECT_COMMUNITY: &str = "Select a community";
/// `SELECT_A_CHANNEL_DESCRIPTOR`.
pub const SELECT_CHANNEL: &str = "Select a channel";
/// The footnote under the pickers.
pub const HINT: &str = "Communities and channels where you can't manage webhooks are hidden.";
/// The empty state when the user may add a webhook nowhere.
pub const EMPTY: &str =
    "You can't manage webhooks in any community. Ask an admin to follow this channel.";
/// `UNKNOWN_CHANNEL_DESCRIPTOR`.
const UNKNOWN_CHANNEL: &str = "Unknown channel";

/// `.root.small { width: 27.5rem }`.
const WIDTH: f32 = confirm::WIDTH;
/// `.banner { height: 5.5rem }`.
const BANNER_HEIGHT: f32 = 88.0;
/// `.sourceGuildIcon`: 48 px.
const SOURCE_ICON: f32 = 48.0;
/// `.sourceChip { height: 2.5rem; max-width: 14rem }`, `.sourceChipIcon { width: 1.125rem }`.
const CHIP_HEIGHT: f32 = 40.0;
const CHIP_MAX_WIDTH: f32 = 224.0;
const CHIP_ICON: f32 = 18.0;
/// `.title { font-size: 1.25rem; line-height: 1.5rem }`.
const TITLE_SIZE: f32 = 20.0;
const TITLE_LINE: f32 = 24.0;
/// `.description { font-size: 0.875rem; line-height: 1.25rem }`.
const BODY_SIZE: f32 = 14.0;
const BODY_LINE: f32 = 20.0;
/// `.hint { font-size: 0.75rem; line-height: 1rem }`.
const HINT_SIZE: f32 = 12.0;
const HINT_LINE: f32 = 16.0;
/// The picker's field: 2.5 rem high (`FormCombobox`), its options at least 2 rem
/// (`.guildOption`, `.channelOption`), the guild avatars 1.5 rem.
const FIELD_HEIGHT: f32 = 40.0;
const OPTION_HEIGHT: f32 = 32.0;
const GUILD_AVATAR: f32 = 24.0;
const CHANNEL_ICON: f32 = 18.0;
/// The picker's label above its field.
const LABEL_SIZE: f32 = 14.0;
const PADDING: f32 = 16.0;

/// Which picker is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
    Community,
    Channel,
}

/// The open modal: which channel is followed, what is chosen, which picker is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// The announcement channel to follow.
    pub channel_id: Snowflake,
    pub guild: Option<Snowflake>,
    pub channel: Option<Snowflake>,
    pub open: Option<Picker>,
}

impl State {
    /// The modal just opened on `channel_id`.
    #[must_use]
    pub const fn new(channel_id: Snowflake) -> Self {
        Self {
            channel_id,
            guild: None,
            channel: None,
            open: None,
        }
    }
}

/// An option of a picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickOption {
    pub id: Snowflake,
    pub name: String,
    /// A channel's category, upper-cased at the option's end.
    pub detail: Option<String>,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowModel {
    /// The followed channel's name, for the banner's chip.
    pub source: Option<String>,
    /// Its community's name, for the banner's icon.
    pub source_guild: Option<String>,
    /// The communities with a target, in sidebar order.
    pub guilds: Vec<PickOption>,
    /// The chosen community's targets.
    pub channels: Vec<PickOption>,
    pub guild: Option<PickOption>,
    pub channel: Option<PickOption>,
    pub open: Option<Picker>,
    /// "Follow" can be pressed.
    pub can_submit: bool,
    /// No community has a target: the empty state instead of the pickers.
    pub empty: bool,
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A picker's field: open its options, or close them.
    TogglePicker(Picker),
    PickGuild(Snowflake),
    PickChannel(Snowflake),
    /// Cancel, Escape, the backdrop.
    Cancel,
    /// "Follow".
    Submit,
}

/// Whether the header of `channel_id` has "Follow": an announcement channel, and the user
/// has MANAGE_WEBHOOKS in some community (`canFollowAnnouncementChannel`).
#[must_use]
pub fn shows_button(app: &App, channel_id: Snowflake) -> bool {
    app.channels
        .by_id
        .get(&channel_id)
        .is_some_and(|channel| channel.r#type == ChannelType::GuildAnnouncement)
        && can_follow(app)
}

fn guild_name(app: &App, guild: Snowflake) -> String {
    app.guilds
        .by_id
        .get(&guild)
        .map(|record| record.guild.name.clone())
        .unwrap_or_default()
}

fn channel_option(app: &App, channel: Snowflake) -> PickOption {
    let found = app.channels.by_id.get(&channel);
    PickOption {
        id: channel,
        name: found
            .and_then(|channel| channel.name.clone())
            .unwrap_or_else(|| UNKNOWN_CHANNEL.to_owned()),
        detail: found
            .and_then(|channel| channel.parent_id)
            .and_then(|parent| app.channels.by_id.get(&parent))
            .and_then(|category| category.name.as_ref())
            .map(|name| name.to_uppercase()),
    }
}

/// The modal of `state`.
#[must_use]
pub fn model(app: &App, state: &State) -> FollowModel {
    let targets = follow_targets(app);
    let source = app.channels.by_id.get(&state.channel_id);
    let guilds: Vec<PickOption> = targets
        .iter()
        .map(|(guild, _)| PickOption {
            id: *guild,
            name: guild_name(app, *guild),
            detail: None,
        })
        .collect();
    let channels: Vec<PickOption> = state
        .guild
        .and_then(|guild| targets.iter().find(|(id, _)| *id == guild))
        .map(|(_, channels)| {
            channels
                .iter()
                .map(|channel| channel_option(app, *channel))
                .collect()
        })
        .unwrap_or_default();
    let guild = state
        .guild
        .and_then(|guild| guilds.iter().find(|option| option.id == guild).cloned());
    let channel = state
        .channel
        .and_then(|channel| channels.iter().find(|option| option.id == channel).cloned());
    FollowModel {
        source: source.and_then(|channel| channel.name.clone()),
        source_guild: source
            .and_then(|channel| channel.guild_id)
            .map(|guild| guild_name(app, guild)),
        empty: guilds.is_empty(),
        can_submit: guild.is_some() && channel.is_some(),
        guilds,
        channels,
        guild,
        channel,
        open: state.open,
    }
}

/// Applies `message` to the open modal and says what the store is told.
pub fn update(state: &mut Option<State>, message: Message, app: &App) -> Vec<UserAction> {
    let Some(open) = state else {
        return Vec::new();
    };
    match message {
        Message::TogglePicker(picker) => {
            // The channel picker is disabled until a community is chosen.
            if picker == Picker::Channel && open.guild.is_none() {
                return Vec::new();
            }
            open.open = (open.open != Some(picker)).then_some(picker);
            Vec::new()
        }
        Message::PickGuild(guild) => {
            open.guild = Some(guild);
            open.channel = None;
            open.open = None;
            Vec::new()
        }
        Message::PickChannel(channel) => {
            open.channel = Some(channel);
            open.open = None;
            Vec::new()
        }
        Message::Cancel => {
            *state = None;
            Vec::new()
        }
        Message::Submit => {
            let shown = model(app, open);
            let (true, Some(target)) = (shown.can_submit, shown.channel) else {
                return Vec::new();
            };
            let channel_id = open.channel_id;
            *state = None;
            vec![UserAction::FollowChannel {
                channel_id,
                target_channel_id: target.id,
            }]
        }
    }
}

/// The header's "Follow": a super-compact secondary button (`Button superCompact
/// fitContent`), after the channel's name.
pub fn header_button<'a, M: Clone + 'a>(on_press: M) -> Element<'a, M> {
    button(
        text(FOLLOW)
            .size(13.0)
            .line_height(LineHeight::Absolute(Pixels(16.0)))
            .font(FONT_SANS_SEMIBOLD),
    )
    .padding(Padding {
        top: 4.0,
        right: 10.0,
        bottom: 4.0,
        left: 10.0,
    })
    .style(palette::button::secondary)
    .on_press(on_press)
    .into()
}

/// `base` with the modal of `model` over it on a dimmed backdrop; Escape and a click beside
/// it cancel.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &FollowModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Cancel);
    let card = view(model).map(wrap);
    iced::widget::stack![
        base,
        crate::screens::main::screenshare::picker::on_escape(
            confirm::backdrop_over(card, close.clone()),
            Some(close),
        ),
    ]
    .into()
}

/// The modal's card.
pub fn view<'a>(model: &FollowModel) -> Element<'a, Message> {
    let mut content = Column::new().spacing(DARK.spacing.s4).push(
        column![
            text(TITLE)
                .size(TITLE_SIZE)
                .line_height(LineHeight::Absolute(Pixels(TITLE_LINE)))
                .font(FONT_SANS_BOLD)
                .width(Fill)
                .align_x(Center),
            text(DESCRIPTION)
                .size(BODY_SIZE)
                .line_height(LineHeight::Absolute(Pixels(BODY_LINE)))
                .width(Fill)
                .align_x(Center)
                .style(muted),
        ]
        .spacing(DARK.spacing.s2),
    );
    if model.empty {
        content = content.push(
            container(
                text(EMPTY)
                    .size(BODY_SIZE)
                    .width(Fill)
                    .align_x(Center)
                    .style(muted),
            )
            .padding(DARK.spacing.s4)
            .width(Fill)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_tertiary.into()),
                border: border::rounded(DARK.radii.lg),
                ..container::Style::default()
            }),
        );
    } else {
        content = content
            .push(picker(
                COMMUNITY,
                SELECT_COMMUNITY,
                model.guild.as_ref(),
                &model.guilds,
                Picker::Community,
                model.open == Some(Picker::Community),
                true,
            ))
            .push(picker(
                CHANNEL,
                SELECT_CHANNEL,
                model.channel.as_ref(),
                &model.channels,
                Picker::Channel,
                model.open == Some(Picker::Channel),
                model.guild.is_some(),
            ))
            .push(
                text(HINT)
                    .size(HINT_SIZE)
                    .line_height(LineHeight::Absolute(Pixels(HINT_LINE)))
                    .style(muted),
            );
    }
    let submit = buttons::primary(FOLLOW);
    let submit = if model.can_submit {
        submit.on_press(Message::Submit)
    } else {
        submit
    };
    let footer = row![
        space().width(Fill),
        buttons::secondary(confirm::CANCEL).on_press(Message::Cancel),
        submit,
    ]
    .spacing(DARK.spacing.s2);
    container(column![
        banner(model),
        container(content).padding(Padding {
            top: DARK.spacing.s5,
            right: PADDING,
            bottom: DARK.spacing.s4,
            left: PADDING,
        }),
        container(footer).padding(PADDING),
    ])
    .width(WIDTH)
    .clip(true)
    .style(card_style)
    .on_glass(Part::Modal, modal::RADIUS)
}

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

/// `.banner`: the source community's icon and the channel's chip on `--background-tertiary`.
fn banner<'a>(model: &FollowModel) -> Element<'a, Message> {
    let mut items = row![].spacing(DARK.spacing.s3).align_y(Center);
    if let Some(guild) = &model.source_guild {
        items = items.push(guild_avatar(guild, SOURCE_ICON));
    }
    if let Some(name) = &model.source {
        items = items.push(
            container(
                row![
                    svg(icons::svg(IconName::Megaphone))
                        .width(CHIP_ICON)
                        .height(CHIP_ICON)
                        .style(|theme: &Theme, _| svg::Style {
                            color: Some(theme.colors().text_primary_muted),
                        }),
                    text(name.clone())
                        .size(16.0)
                        .line_height(LineHeight::Absolute(Pixels(20.0)))
                        .font(FONT_SANS_SEMIBOLD)
                        .wrapping(Wrapping::None),
                ]
                .spacing(DARK.spacing.s2)
                .align_y(Center),
            )
            .height(CHIP_HEIGHT)
            .max_width(CHIP_MAX_WIDTH)
            .center_y(CHIP_HEIGHT)
            .clip(true)
            .padding(Padding {
                left: DARK.spacing.s3,
                right: DARK.spacing.s3,
                ..Padding::ZERO
            })
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_modifier_accent.into()),
                text_color: Some(theme.colors().text_primary),
                border: border::rounded(DARK.radii.md),
                ..container::Style::default()
            }),
        );
    }
    column![
        container(items).center(Fill).height(BANNER_HEIGHT),
        container(space())
            .width(Fill)
            .height(1)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_header_secondary.into()),
                ..container::Style::default()
            }),
    ]
    .width(Fill)
    .into()
}

/// A guild's round picture: its acronym on `--background-modifier-accent`.
fn guild_avatar<'a>(name: &str, size: f32) -> Element<'a, Message> {
    container(
        text(acronym(name))
            .size(size * 0.4)
            .font(FONT_SANS_MEDIUM)
            .style(palette::text::default),
    )
    .center(size)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_modifier_accent.into()),
        text_color: Some(theme.colors().text_primary),
        border: border::rounded(f32::MAX),
        ..container::Style::default()
    })
    .into()
}

/// One picker: its label, its field (the chosen option or the placeholder, the caret), its
/// options under it while open.
fn picker<'a>(
    label: &'static str,
    placeholder: &'static str,
    chosen: Option<&PickOption>,
    options: &[PickOption],
    which: Picker,
    open: bool,
    enabled: bool,
) -> Element<'a, Message> {
    let value: Element<'a, Message> = match chosen {
        Some(option) => option_row(option, which),
        None => text(placeholder)
            .size(BODY_SIZE)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            })
            .into(),
    };
    let caret = svg(icons::svg(IconName::CaretDown))
        .width(16.0)
        .height(16.0)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let field = button(
        row![container(value).width(Fill), caret]
            .align_y(Center)
            .height(Fill),
    )
    .width(Fill)
    .height(FIELD_HEIGHT)
    .padding(Padding {
        left: 12.0,
        right: 12.0,
        ..Padding::ZERO
    })
    .style(move |theme: &Theme, _| {
        let colors = theme.colors();
        button::Style {
            background: Some(colors.background_tertiary.into()),
            text_color: colors.text_primary,
            border: border::rounded(DARK.radii.md).width(1).color(if open {
                colors.brand_primary
            } else {
                colors.background_modifier_accent
            }),
            ..button::Style::default()
        }
    });
    let field = if enabled {
        field.on_press(Message::TogglePicker(which))
    } else {
        field
    };
    let mut column = Column::new().spacing(DARK.spacing.s2).push(
        text(label)
            .size(LABEL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .style(palette::text::default),
    );
    column = column.push(field);
    if open {
        let list = Column::with_children(options.iter().map(|option| {
            let message = match which {
                Picker::Community => Message::PickGuild(option.id),
                Picker::Channel => Message::PickChannel(option.id),
            };
            button(option_row(option, which))
                .width(Fill)
                .height(OPTION_HEIGHT)
                .padding(Padding {
                    left: 8.0,
                    right: 8.0,
                    ..Padding::ZERO
                })
                .style(|theme: &Theme, status| button::Style {
                    background: matches!(status, button::Status::Hovered)
                        .then(|| theme.colors().background_modifier_hover.into()),
                    text_color: theme.colors().text_primary,
                    border: border::rounded(DARK.radii.sm),
                    ..button::Style::default()
                })
                .on_press(message)
                .into()
        }));
        column = column.push(
            container(list)
                .width(Fill)
                .padding(4)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_secondary.into()),
                    border: border::rounded(DARK.radii.md)
                        .width(1)
                        .color(theme.colors().background_modifier_accent),
                    ..container::Style::default()
                }),
        );
    }
    column.into()
}

/// An option: a guild's avatar and name, or a channel's icon, name and category.
fn option_row<'a>(option: &PickOption, which: Picker) -> Element<'a, Message> {
    let name = text(option.name.clone())
        .size(BODY_SIZE)
        .wrapping(Wrapping::None)
        .style(palette::text::default);
    let content = match which {
        Picker::Community => row![guild_avatar(&option.name, GUILD_AVATAR), name],
        Picker::Channel => {
            let icon = svg(icons::svg(IconName::Hash))
                .width(CHANNEL_ICON)
                .height(CHANNEL_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_tertiary),
                });
            let mut content = row![icon, container(name).width(Fill).clip(true)];
            if let Some(category) = &option.detail {
                content = content.push(text(category.clone()).size(12.0).style(|theme: &Theme| {
                    text::Style {
                        color: Some(theme.colors().text_tertiary),
                    }
                }));
            }
            content
        }
    };
    content
        .spacing(DARK.spacing.s2)
        .align_y(Center)
        .height(OPTION_HEIGHT)
        .into()
}
