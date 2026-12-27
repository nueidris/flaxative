//! The "Notification settings" modal of a guild (Daily use spec §3.4;
//! `fork:fluxer_app/src/features/guild/components/modals/GuildNotificationSettingsModal.{tsx,module.css}`),
//! opened by "Notification settings" of the guild and channel menus
//! (`UserAction::OpenNotificationSettings`, which the store ignores: the modal is view
//! state, [`State`]).
//!
//! ```text
//! | Notification settings                                     x |
//! | Mute Forked                                           (o  ) |
//! | Muting a community hides its unread badge and prevents …    |
//! | Community notification settings                             |
//! | (•) All messages                                            |
//! | ( ) Only mentions                                           |
//! | ( ) Nothing                                                 |
//! | Suppress @everyone and @here                          (o  ) |
//! | Suppress all role mentions                            (o  ) |
//! | Mobile push notifications                             (  o) |
//! | Notification overrides                                      |
//! | [Select a channel or category                          v]   |
//! | CHANNEL OR CATEGORY        ALL   MENTIONS  NOTHING   MUTE   |
//! | +---------------------------------------------------------+ |
//! | | # releases                [x]    [ ]      [ ]      [x]  (x)
//! | |   Lobby                                                 | |
//! | +---------------------------------------------------------+ |
//! ```
//!
//! What it shows is the store's ([`flaxative_core::notif_settings::guild_settings_modal`]);
//! every control is a [`Control`] ([`controls`]) whose message the screen turns into a
//! `UserAction::SetGuildNotifications` (the store shows it at once and sends the changes
//! merged 3 s after the last one). The original's "Unread badges" (behind the advanced
//! unread-badge option) and "Reply mention preference" (saved through the member profile)
//! are left out (owner 7, `docs/parity/dailyuse.md`). The desktop layout of the overrides
//! table is drawn (the original's ≥ 1024 px media query): a remove button shows on the
//! right edge of the hovered row. The X, a click beside the card and Escape close it.

use flaxative_core::notif_settings::{
    NotifModalModel, OverrideRow, SwitchRow, guild_settings_modal,
};
use flaxative_core::{App, GuildKey, GuildNotifChange, OverrideChange, UserAction};
use fluxer_proto::Snowflake;
use fluxer_proto::models::MessageNotifications;
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, button, checkbox, column, container, hover, mouse_area, pick_list, row, scrollable,
    space, svg, text, toggler,
};
use iced::{Center, Fill, Length, Padding, Pixels, border};

use crate::Element;
use crate::screens::settings::Choice;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::widgets::modal;

/// `Modal.Root size="medium"`: `.root.medium { width: 37.5rem }`.
pub const WIDTH: f32 = 600.0;
/// `.container { gap: 1.5rem }`.
const SECTION_GAP: f32 = 24.0;
/// `.notificationSection`, `.overridesSection { gap: 0.75rem }`.
const TITLE_GAP: f32 = 12.0;
/// `.suppressSection { gap: 1rem }`.
const SWITCH_GAP: f32 = 16.0;
/// `.sectionTitle { font-size: 0.875rem; font-weight: 600; line-height: 1.4 }`.
const SECTION_TITLE_SIZE: f32 = 14.0;
const SECTION_TITLE_LINE: f32 = 19.6;
/// `FormSwitch.module.css`: `.container { min-height: 2.75rem; gap: 1rem; padding: 0.25rem 0 }`,
/// `.labelContainer { gap: 0.25rem }`, `.label`, `.description { font-size: 0.875rem;
/// line-height: 1.25rem }`.
const SWITCH_MIN_HEIGHT: f32 = 44.0;
const SWITCH_LABEL_GAP: f32 = 4.0;
const SWITCH_TEXT: f32 = 14.0;
const SWITCH_LINE: f32 = 20.0;
/// The switch, 1.5rem high (iced's toggler is twice as wide as high).
const SWITCH_SIZE: f32 = 22.0;
/// `RadioGroup.module.css`: `.group { gap: var(--spacing-1-5) }`, `.radioGroupOption {
/// gap: var(--spacing-2); padding: var(--spacing-1) 0 }`, `--radio-indicator-size: 1.125rem`,
/// `.labelText { font-size: 0.9375rem; font-weight: 500; line-height: 1.4 }`.
const RADIO_GAP: f32 = 6.0;
const RADIO_INNER_GAP: f32 = 8.0;
const RADIO_SIZE: f32 = 18.0;
const RADIO_TEXT: f32 = 15.0;
const RADIO_LINE: f32 = 21.0;
/// `.overridesHeader { margin-top: 0.5rem; gap: 0.5rem; padding: 0.5rem 0.75rem;
/// font-size: 0.75rem; font-weight: 600 }`.
const HEADER_MARGIN: f32 = 8.0;
const CELL_GAP: f32 = 8.0;
const HEADER_TEXT: f32 = 12.0;
/// `.overrideItem { border-radius: 0.5rem; border: 0.0625rem; padding: 0.75rem;
/// min-height: 4rem }`.
const ROW_RADIUS: f32 = 8.0;
const ROW_PADDING: f32 = 12.0;
const ROW_MIN_HEIGHT: f32 = 64.0;
/// `.channelInfo { gap: 0.5rem }`, the icon 20 px; `.channelName { font-size: 0.875rem;
/// font-weight: 500 }`, `.categoryName { font-size: 0.75rem }`, both `line-height: 1.4`.
const INFO_GAP: f32 = 8.0;
const CHANNEL_ICON: f32 = 20.0;
const NAME_SIZE: f32 = 14.0;
const NAME_LINE: f32 = 19.6;
const CATEGORY_SIZE: f32 = 12.0;
const CATEGORY_LINE: f32 = 16.8;
/// `Checkbox`: 24 px.
const CHECKBOX: f32 = 24.0;
/// `.removeButton { height: 1.5rem; width: 1.5rem; inset-inline-end: -0.75rem }`, its X 14 px
/// bold.
const REMOVE_SIZE: f32 = 24.0;
const REMOVE_ICON: f32 = 14.0;
/// The grid's columns, `2fr 1fr 1fr 1fr 1fr`.
const NAME_COLUMN: u16 = 2;
const COLUMN: u16 = 1;
/// Between the content and its scroller.
const SCROLLBAR_GAP: f32 = 4.0;
/// The room the window leaves around the card (`max-height: calc(100svh - 3rem)`).
const WINDOW_MARGIN: f32 = 48.0;

/// The modal's view state: the guild whose settings are open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub guild_id: Option<Snowflake>,
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Open this modal from the active channel header.
    Open(Snowflake),
    /// A switch, an option, a checkbox or a remove button.
    Change(GuildNotifChange),
    /// A channel or category picked in "Select a channel or category".
    Pick(Snowflake),
    /// The X, a click beside the card, Escape.
    Close,
}

/// One control of the modal: what it is labelled, whether it is on, what a click sends; in
/// the overrides table, the channel of its row.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub label: String,
    pub channel_id: Option<Snowflake>,
    pub checked: bool,
    pub message: Message,
}

/// The guild whose modal is open in `local`.
#[must_use]
pub fn open_guild(local: &crate::Local) -> Option<Snowflake> {
    local.account.menus.notification_settings.guild_id
}

/// The modal open in `local`, as the store has it now; `None` while it is closed or for a
/// guild the store no longer knows.
#[must_use]
pub fn model(app: &App, local: &crate::Local) -> Option<NotifModalModel> {
    guild_settings_modal(app, open_guild(local)?)
}

/// Opens the modal when `actions` (what a menu told the store) has
/// `UserAction::OpenNotificationSettings`.
pub fn open_on(state: &mut State, actions: &[UserAction]) {
    if let Some(guild_id) = actions.iter().find_map(|action| match action {
        UserAction::OpenNotificationSettings { guild_id } => Some(*guild_id),
        _ => None,
    }) {
        state.guild_id = Some(guild_id);
    }
}

/// The active channel's guild for the header bell; a stale or private channel is not a target.
#[must_use]
pub fn header_guild(app: &App) -> Option<Snowflake> {
    app.session.user()?;
    let channel = app.channels.by_id.get(&app.ui.selected_channel?)?;
    if !flaxative_core::selectors::sidebar::can_view(app, channel) {
        return None;
    }
    channel.guild_id.filter(|guild| app.guilds.by_id.contains_key(guild))
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    if let Message::Open(guild_id) = &message {
        if header_guild(app) != Some(*guild_id) {
            return Vec::new();
        }
        let actions = vec![UserAction::OpenNotificationSettings { guild_id: *guild_id }];
        open_on(state, &actions);
        return actions;
    }
    let Some(guild_id) = state.guild_id else {
        return Vec::new();
    };
    let change = match message {
        Message::Open(_) => unreachable!("handled before matching modal changes"),
        Message::Close => {
            state.guild_id = None;
            return Vec::new();
        }
        Message::Change(change) => change,
        // `handleAddOverride`: a channel that has an override keeps it.
        Message::Pick(channel_id) => {
            let exists = guild_settings_modal(app, guild_id).is_some_and(|model| {
                model
                    .overrides
                    .iter()
                    .any(|row| row.channel_id == channel_id)
            }) || app
                .notif_settings
                .get(GuildKey::Guild(guild_id))
                .is_some_and(|settings| settings.channel_overrides.contains_key(&channel_id));
            if exists {
                return Vec::new();
            }
            GuildNotifChange::Override {
                channel_id,
                change: OverrideChange::Add,
            }
        }
    };
    vec![UserAction::SetGuildNotifications {
        guild: GuildKey::Guild(guild_id),
        change,
    }]
}

/// The level columns of the overrides table: "All", "Mentions", "Nothing".
const LEVELS: [MessageNotifications; 3] = [
    MessageNotifications::AllMessages,
    MessageNotifications::OnlyMentions,
    MessageNotifications::NoMessages,
];

/// Every control of `model`, in the order drawn: the mute switch, the levels, the suppress
/// switches, mobile push, then each override row's "All", "Mentions", "Nothing", "Mute" and
/// "Remove override".
#[must_use]
pub fn controls(model: &NotifModalModel) -> Vec<Control> {
    let guild = |label: &str, checked: bool, change: GuildNotifChange| Control {
        label: label.to_owned(),
        channel_id: None,
        checked,
        message: Message::Change(change),
    };
    let mut controls = vec![guild(
        &model.mute.label,
        model.mute.checked,
        GuildNotifChange::Mute(!model.mute.checked),
    )];
    controls.extend(model.levels.iter().map(|option| {
        guild(
            &option.label,
            option.selected,
            GuildNotifChange::Level(option.level),
        )
    }));
    controls.extend([
        guild(
            &model.suppress_everyone.label,
            model.suppress_everyone.checked,
            GuildNotifChange::SuppressEveryone(!model.suppress_everyone.checked),
        ),
        guild(
            &model.suppress_roles.label,
            model.suppress_roles.checked,
            GuildNotifChange::SuppressRoles(!model.suppress_roles.checked),
        ),
        guild(
            &model.mobile_push.label,
            model.mobile_push.checked,
            GuildNotifChange::MobilePush(!model.mobile_push.checked),
        ),
    ]);
    for row in &model.overrides {
        let cell = |label: &str, checked: bool, change: GuildNotifChange| Control {
            label: label.to_owned(),
            channel_id: Some(row.channel_id),
            checked,
            message: Message::Change(change),
        };
        for (index, level) in LEVELS.into_iter().enumerate() {
            controls.push(cell(
                &model.columns[index + 1],
                row.checked[index],
                GuildNotifChange::Override {
                    channel_id: row.channel_id,
                    change: OverrideChange::Level(level),
                },
            ));
        }
        controls.push(cell(
            &model.columns[4],
            row.muted,
            GuildNotifChange::Override {
                channel_id: row.channel_id,
                change: OverrideChange::Mute(!row.muted),
            },
        ));
        controls.push(cell(
            &model.remove_label,
            false,
            GuildNotifChange::RemoveOverride {
                channel_id: row.channel_id,
            },
        ));
    }
    controls
}

/// The entries of "Select a channel or category": the categories, then the other channels,
/// each by its name (`selectOptions`).
#[must_use]
pub fn picker_choices(model: &NotifModalModel) -> Vec<Choice<Snowflake>> {
    model
        .picker
        .iter()
        .map(|option| Choice::new(option.channel_id, option.label.clone()))
        .collect()
}

/// `base` with the modal of `model` over it; its messages go through `map`.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    model: &NotifModalModel,
    names: Option<&crate::widgets::emoji::EmojiImages<'_>>,
    map: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let close = map(Message::Close);
    modal::over(base, card_with(app, model, names).map(map), close)
}

/// The card: the title with the X over the scrolling content, at most the window's height
/// less [`WINDOW_MARGIN`].
pub fn card<'a>(app: &App, model: &NotifModalModel) -> Element<'a, Message> {
    card_with(app, model, None)
}

/// [`card`] with the channels' names' emoji drawn as images from `names` (#655).
pub fn card_with<'a>(
    app: &App,
    model: &NotifModalModel,
    names: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    let mut controls = controls(model).into_iter();
    let mut next = move || {
        controls.next().unwrap_or(Control {
            label: String::new(),
            channel_id: None,
            checked: false,
            message: Message::Close,
        })
    };

    let mute = switch_row(&model.mute, next().message);
    let levels = model
        .levels
        .iter()
        .fold(Column::new().spacing(RADIO_GAP), |options, option| {
            options.push(radio_row(&option.label, option.selected, next().message))
        });
    let level_section = column![section_title(&model.level_title), levels].spacing(TITLE_GAP);
    let suppress = column![
        switch_row(&model.suppress_everyone, next().message),
        switch_row(&model.suppress_roles, next().message),
    ]
    .spacing(SWITCH_GAP);
    let mobile_push = switch_row(&model.mobile_push, next().message);

    let picker = pick_list(picker_choices(model), None::<Choice<Snowflake>>, |choice| {
        Message::Pick(choice.value)
    })
    .placeholder(model.picker_placeholder.clone())
    .text_size(SWITCH_TEXT)
    .width(Fill);
    let mut overrides = column![section_title(&model.overrides_title), picker].spacing(TITLE_GAP);
    if !model.overrides.is_empty() {
        let mut table = Column::new()
            .spacing(TITLE_GAP)
            .push(table_header(&model.columns));
        for row in &model.overrides {
            let cells: Vec<Control> = (0..5).map(|_| next()).collect();
            table = table.push(override_row(app, row, cells, names));
        }
        overrides = overrides.push(table);
    }

    let content = column![mute, level_section, suppress, mobile_push, overrides]
        .spacing(SECTION_GAP)
        .width(Fill);
    let scroller = scrollable(container(content).padding(Padding {
        right: REMOVE_SIZE / 2.0,
        ..Padding::ZERO
    }))
    .direction(scrollable::Direction::Vertical(
        // A thin scroller beside the content, not over it.
        scrollable::Scrollbar::new()
            .width(4)
            .scroller_width(4)
            .spacing(SCROLLBAR_GAP),
    ))
    .height(Length::Shrink);
    let card = modal::card(
        &model.title,
        Some(Message::Close),
        scroller.into(),
        Vec::new(),
        WIDTH,
    );
    container(card).padding(WINDOW_MARGIN / 2.0).into()
}

/// `.sectionTitle`.
fn section_title<'a>(title: &str) -> Element<'a, Message> {
    text(title.to_owned())
        .size(SECTION_TITLE_SIZE)
        .line_height(Pixels(SECTION_TITLE_LINE))
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        })
        .into()
}

/// A form `Switch`: the label (and its description under it) on the left, the switch on
/// the right, at least 2.75rem high; a click on the label toggles it too
/// (`.labelContainer.clickable`).
fn switch_row<'a>(switch: &SwitchRow, message: Message) -> Element<'a, Message> {
    let label = text(switch.label.clone())
        .size(SWITCH_TEXT)
        .line_height(Pixels(SWITCH_LINE))
        .font(FONT_SANS_MEDIUM)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let description = switch.description.clone().map(|description| {
        container(
            text(description)
                .size(SWITCH_TEXT)
                .line_height(Pixels(SWITCH_LINE))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        )
        // `.description { padding-inline-end: 1rem }`.
        .padding(Padding {
            right: 16.0,
            ..Padding::ZERO
        })
    });
    let labels = mouse_area(
        container(column![label].push(description).spacing(SWITCH_LABEL_GAP)).width(Fill),
    )
    .on_press(message.clone());
    container(
        row![
            // `min-height: 2.75rem` with the padding.
            space().width(0).height(SWITCH_MIN_HEIGHT - 8.0),
            labels,
            toggler(switch.checked)
                .size(SWITCH_SIZE)
                .on_toggle(move |_| message.clone()),
        ]
        .spacing(SWITCH_GAP)
        .align_y(Center),
    )
    .padding(Padding::from([4, 0]))
    .width(Fill)
    .into()
}

/// A `RadioGroup` option: the round indicator, filled when chosen, then the label
/// (`--text-primary` when chosen or hovered, else `--text-secondary`).
fn radio_row<'a>(label: &str, chosen: bool, message: Message) -> Element<'a, Message> {
    let indicator = container(
        container(space())
            .width(8)
            .height(8)
            .style(move |theme: &Theme| container::Style {
                background: chosen.then(|| theme.colors().brand_primary_fill.into()),
                border: border::rounded(4),
                ..container::Style::default()
            }),
    )
    .center(RADIO_SIZE)
    .style(move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: chosen.then(|| colors.brand_primary.into()),
            // The light theme's rings (`RadioGroup.module.css:16-21`).
            border: border::rounded(RADIO_SIZE / 2.0).width(2).color(
                crate::theme::palette::radio_ring(
                    theme,
                    chosen,
                    if chosen {
                        colors.brand_primary
                    } else {
                        colors.interactive_muted
                    },
                ),
            ),
            ..container::Style::default()
        }
    });
    button(
        row![
            indicator,
            text(label.to_owned())
                .size(RADIO_TEXT)
                .line_height(Pixels(RADIO_LINE))
                .font(FONT_SANS_MEDIUM)
                .width(Fill),
        ]
        .spacing(RADIO_INNER_GAP)
        .align_y(Center),
    )
    .width(Fill)
    .padding(Padding::from([4, 0]))
    .on_press(message)
    .style(move |theme: &Theme, status| {
        let colors = theme.colors();
        let bright = chosen || matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            text_color: if bright {
                colors.text_primary
            } else {
                colors.text_secondary
            },
            ..button::Style::default()
        }
    })
    .into()
}

/// The table's header (`.overridesHeader`): the column names in capitals, `--text-tertiary`.
fn table_header<'a>(columns: &[String; 5]) -> Element<'a, Message> {
    let cell = |label: &str, portion: u16, centred: bool| {
        let label = text(label.to_uppercase())
            .size(HEADER_TEXT)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            });
        let cell = container(label).width(Length::FillPortion(portion));
        if centred {
            cell.center_x(Length::FillPortion(portion))
        } else {
            cell
        }
    };
    container(
        row![
            cell(&columns[0], NAME_COLUMN, false),
            cell(&columns[1], COLUMN, true),
            cell(&columns[2], COLUMN, true),
            cell(&columns[3], COLUMN, true),
            // `.overridesHeaderCellMute { padding-inline-start: 0.5rem }`.
            container(cell(&columns[4], COLUMN, true))
                .padding(Padding {
                    left: 8.0,
                    ..Padding::ZERO
                })
                .width(Length::FillPortion(COLUMN)),
        ]
        .spacing(CELL_GAP),
    )
    .padding(Padding {
        top: HEADER_MARGIN + 8.0,
        right: ROW_PADDING,
        bottom: 8.0,
        left: ROW_PADDING,
    })
    .into()
}

/// One override (`.overrideItem`): the channel's icon, name and category, the three level
/// checkboxes and the mute checkbox; the remove button over the row's right edge while the
/// row is hovered. `cells` are its five controls as [`controls`] gives them.
fn override_row<'a>(
    app: &App,
    item: &OverrideRow,
    cells: Vec<Control>,
    names: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    let icon = if item.is_category {
        IconName::Folder
    } else {
        app.channels
            .by_id
            .get(&item.channel_id)
            .map_or(IconName::Hash, |channel| {
                icons::for_channel(flaxative_core::selectors::sidebar::row_icon(app, channel))
            })
    };
    let icon = svg(icons::svg(icon))
        .width(CHANNEL_ICON)
        .height(CHANNEL_ICON)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_tertiary),
        });
    // The name's emoji as images (#655).
    let name = crate::widgets::emoji_text::name(&item.name, names)
        .size(NAME_SIZE)
        .line_height(NAME_LINE)
        .font(FONT_SANS_MEDIUM)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let category = item.category.clone().map(|category| {
        text(category)
            .size(CATEGORY_SIZE)
            .line_height(Pixels(CATEGORY_LINE))
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            })
    });
    let info = row![
        icon,
        container(column![name].push(category))
            .width(Fill)
            .clip(true),
    ]
    .spacing(INFO_GAP)
    .align_y(Center)
    .width(Length::FillPortion(NAME_COLUMN));

    let mut cells = cells.into_iter();
    let mut grid = row![
        // `min-height: 4rem` with the padding.
        space().width(0).height(ROW_MIN_HEIGHT - 2.0 * ROW_PADDING),
        info
    ]
    .spacing(CELL_GAP)
    .align_y(Center);
    for _ in 0..4 {
        let Some(control) = cells.next() else { break };
        let message = control.message;
        grid = grid.push(
            container(
                checkbox(control.checked)
                    .size(CHECKBOX)
                    .on_toggle(move |_| message.clone()),
            )
            .center_x(Length::FillPortion(COLUMN)),
        );
    }
    let boxed = container(grid)
        .padding(ROW_PADDING)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            border: border::rounded(ROW_RADIUS)
                .width(1)
                .color(theme.colors().background_header_secondary),
            ..container::Style::default()
        });
    let base = container(boxed).padding(Padding {
        right: REMOVE_SIZE / 2.0,
        ..Padding::ZERO
    });
    match cells.next() {
        Some(remove) => hover(
            base,
            container(remove_button(remove.message))
                .align_right(Fill)
                .center_y(Fill),
        ),
        None => base.into(),
    }
}

/// `.removeButton` on a wide window: a `--status-danger` disc with a white bold X, 0.8
/// opaque while hovered.
fn remove_button<'a>(message: Message) -> Element<'a, Message> {
    button(
        svg(icons::svg(IconName::X))
            .width(REMOVE_ICON)
            .height(REMOVE_ICON)
            .style(|_: &Theme, _| svg::Style {
                color: Some(iced::Color::WHITE),
            }),
    )
    .width(REMOVE_SIZE)
    .height(REMOVE_SIZE)
    .padding((REMOVE_SIZE - REMOVE_ICON) / 2.0)
    .on_press(message)
    .style(|theme: &Theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let fill = theme.colors().status_danger;
        button::Style {
            background: Some(if hovered { fill.scale_alpha(0.8) } else { fill }.into()),
            border: border::rounded(REMOVE_SIZE / 2.0),
            ..button::Style::default()
        }
    })
    .into()
}
