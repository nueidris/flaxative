//! The bar above the message view: the open channel's icon, name and topic, and the member
//! list toggle (`fork:fluxer_app/src/features/channel/components/ChannelHeader.module.css`).
//! In a voice call, the chat button shows or hides the channel's chat under the compact
//! call (`CompactCallHeightToggleButton.tsx`). In a DM, the voice call button starts, joins
//! or leaves its call and the video call button starts or joins it, or in it turns the
//! camera on or off (`CallButtons.tsx`). Text chat 30 adds the pins button
//! (`ChannelPinsButton.tsx`), the search bar ([`search::bar`](super::search::bar)) after the
//! member list toggle, and the inbox button last (`UtilityButtons.tsx` `InboxButton`), in the
//! order of `ChannelHeader.tsx`. Text chat 73 puts the [`update_button`](super::update_button)
//! between the search bar and the inbox (`ChannelHeader.tsx:1152`). Under the client's title
//! bar (#1500, [`crate::widgets::title_bar::bar_drawn`]) both are the bar's and the header
//! leaves them out; under the system's title bar they stay here. A DM, a group DM or personal notes shows its 32 px picture
//! before the name and the DM buttons (Pins, "Create group DM" / "Add friends to group",
//! [`super::dms::header_model`]) in place of that pins button; a group DM has the members
//! toggle. Personal notes show their icon and "Personal notes", Pins only (no call buttons).
//! Every other channel shows its type's icon (`ChannelIcon`, spec §18.2), and the chat button
//! of a voice channel counts the chat's unread messages while the chat is hidden.
//! Text and announcement channels with threads have a "Threads" browser button. A thread
//! in the full view (Text chat 44) has the [thread crumb](super::threads::crumb) for its
//! title and the thread's buttons (the bell, "Threads", "Thread members") in place of the
//! member list toggle.
//! An announcement channel has "Follow" after its name when the user may follow it
//! somewhere ([`announcements::follow`], `ChannelHeader.tsx:873-878`).

use fluxer_proto::Snowflake;
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{button, column, container, row, space, stack, svg, text};
use iced::{Center, Fill, Padding, Pixels};

use super::calls::dm_header::CallButtonModel;
use super::dms::{self, HeaderModel as DmHeaderModel};
use super::media::{self, Animate};
use super::model::HeaderModel;
use super::sidebar::divider;
use super::threads::crumb::{self, CrumbModel};
use super::{Message, announcements, call, search, threads};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette, skin};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;
use crate::widgets::panel::panel;
use crate::widgets::tooltip;
use flaxative_core::selectors::sidebar::ChannelIcon;
use flaxative_core::theme_css::Part;

/// The channel name: body size, semibold.
const NAME_SIZE: f32 = 16.0;
const NAME_LINE_HEIGHT: f32 = 20.0;
/// The topic: `font-size: 0.875rem`.
const TOPIC_SIZE: f32 = 14.0;
/// The channel type glyph and the toolbar glyphs.
const ICON_SIZE: f32 = 20.0;
/// A toolbar button.
const TOOL_BUTTON: f32 = 32.0;
/// The hairline between name and topic: 1 px wide, 24 px high.
const SEPARATOR_HEIGHT: f32 = 24.0;

/// The header's Text chat 30 tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tools<'q> {
    /// The pins button, and whether its popout is open; `None` where pins are not shown.
    pub pins: Option<bool>,
    /// The search bar with its query; `None` without an open channel.
    pub search: Option<&'q str>,
    /// The search scope the bar's glass shows, and whether its menu is open (#395).
    pub search_scope: Option<search::bar::Scope>,
    /// The inbox popout is open.
    pub inbox_open: bool,
    /// Guild-scoped notification settings for the open channel, if it belongs to a guild.
    pub notification_settings: Option<Snowflake>,
    /// "Follow" after the name of this announcement channel (Text chat 48).
    pub follow: Option<Snowflake>,
    /// The selected text channel's thread browser and whether it is open.
    pub thread_browser: Option<(Snowflake, bool)>,
    /// "Keyboard hints": the pins and inbox tooltips show their shortcut (Settings plan
    /// Task 20).
    pub keyboard_hints: bool,
    /// The thread side panel is open beside the channel: no topic, a narrower search bar
    /// (`.headerContainerThreadPanelOpen`, #656).
    pub thread_panel: Option<PanelHeader>,
    /// The ordinary header is narrow enough to compact the search and tool gaps.
    pub compact: bool,
}

/// The header beside the thread panel (`.headerContainerThreadPanelOpen`): wide, or at most
/// [`NARROW_MAX`] wide (`@container (max-width: 32rem)`), where the search bar shrinks to a
/// button's size so the channel's name keeps its room (#656).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelHeader {
    Wide,
    Narrow,
}

/// `@container (max-width: 32rem)` of the header beside the thread panel.
pub const NARROW_MAX: f32 = 512.0;

/// The header beside the thread panel when it is `width` wide.
#[must_use]
pub fn panel_header(width: f32) -> PanelHeader {
    if crate::widgets::width_switch::is_narrow(width, NARROW_MAX) {
        PanelHeader::Narrow
    } else {
        PanelHeader::Wide
    }
}

/// The search bar's width in the header, beside the thread panel or not.
#[must_use]
pub fn search_width(panel: Option<PanelHeader>) -> f32 {
    match panel {
        None => search::bar::WIDTH,
        Some(PanelHeader::Wide) => search::bar::WIDTH_THREAD_PANEL,
        Some(PanelHeader::Narrow) => search::bar::WIDTH_COLLAPSED,
    }
}

/// Normal headers need room for the fixed controls, search and a visible channel name.
/// The existing thread-panel width query is independent.
pub const COMPACT_MAX: f32 = 680.0;

#[must_use]
pub fn compact(width: f32) -> bool {
    crate::widgets::width_switch::is_narrow(width, COMPACT_MAX)
}

#[must_use]
pub fn toolbar_gap(compact: bool) -> f32 {
    if compact { 12.0 } else { DARK.spacing.s4 }
}

#[must_use]
pub fn laid_out_search_width(panel: Option<PanelHeader>, compact: bool) -> f32 {
    if compact { search::bar::WIDTH_COLLAPSED } else { search_width(panel) }
}

/// The pins button's shortcut (`chat_toggle_pins`, `ChannelPinsButton.tsx:70`).
pub const PINS_KEYS: &[&str] = &["Ctrl", "P"];
/// The inbox button's shortcut (`chat_toggle_inbox`, `UtilityButtons.tsx:107`).
pub const INBOX_KEYS: &[&str] = &["Ctrl", "I"];

/// The pins button's label (`PINNED_MESSAGES_DESCRIPTOR`).
pub const PINS_LABEL: &str = "Pinned messages";
/// The inbox button's label (`INBOX_DESCRIPTOR`).
pub const INBOX_LABEL: &str = "Inbox";
/// `CHANNEL_HEADER_DM_AVATAR_SIZE_PX`.
const DM_AVATAR: f32 = 32.0;
/// `SHOW_MEMBERS_DESCRIPTOR` and `HIDE_MEMBERS_DESCRIPTOR` (`channel_header/shared.ts:62-66`).
pub const SHOW_MEMBERS: &str = "Show members";
pub const HIDE_MEMBERS: &str = "Hide members";

/// The header: `--layout-header-height` high, on `--background-secondary-lighter`.
/// `chat` is whether the chat is shown, while the call view is; `calls` are a DM's call
/// buttons (voice, video); `dm` the picture and buttons of a DM; `update` the update button, drawn by
/// [`super::update_button`], while there is one.
#[expect(
    clippy::too_many_arguments,
    reason = "the header's parts come from the model, the store and the window"
)]
pub fn view<'a>(
    header: &HeaderModel,
    favorite: Option<(super::FavoriteActor, fluxer_proto::prefs::FavoriteChannelEdit)>,
    chat: Option<bool>,
    calls: &[CallButtonModel],
    tools: Tools<'_>,
    dm: Option<&DmHeaderModel>,
    thread: Option<&CrumbModel>,
    media: &media::State,
    names: Option<&EmojiImages<'_>>,
    update: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let layout = DARK.layout;
    let spacing = DARK.spacing;
    let gap = toolbar_gap(tools.compact);

    let thread_title = thread.map(|thread| {
        crumb::title(thread, names)
            .map(|message| Message::Threads(threads::Message::Header(message)))
    });
    let thread_buttons = thread.map(|thread| {
        crumb::buttons(thread)
            .into_iter()
            .fold(row![].spacing(gap), |buttons, button| {
                buttons
                    .push(button.map(|message| Message::Threads(threads::Message::Header(message))))
            })
    });
    let left = header
        .channel_name
        .as_ref()
        .filter(|_| thread.is_none())
        .map(|name| {
            // Personal notes show their icon, not the user's picture (`ChannelHeader.tsx:827-843`).
            let picture = dm.filter(|_| header.icon != Some(ChannelIcon::Notes));
            let icon: Element<'a, Message> = match picture {
                Some(dm) => dms::picture(
                    dm.channel_id,
                    &dm.avatar,
                    dm.status.clone(),
                    DM_AVATAR,
                    crate::theme::view_color(|colors| colors.background_secondary_lighter),
                    media,
                    Animate::No,
                ),
                None => svg(icons::svg(icons::for_channel(
                    header.icon.unwrap_or(ChannelIcon::Text),
                )))
                .width(ICON_SIZE)
                .height(ICON_SIZE)
                .style(palette::svg::icon_muted)
                .into(),
            };
            let name = emoji_text::name(name, names)
                .size(NAME_SIZE)
                .line_height(NAME_LINE_HEIGHT)
                .font(FONT_SANS_SEMIBOLD);
            // Beside the thread panel the topic is hidden (`.topicContainer { display: none }`).
            let topic = header
                .topic
                .as_ref()
                .filter(|_| tools.thread_panel.is_none() && !tools.compact)
                .map(|topic| {
                    // One line: the first line of the topic, cut where the header ends.
                    let first_line = topic.lines().next().unwrap_or_default().to_owned();
                    row![
                        container(space()).width(1).height(SEPARATOR_HEIGHT).style(
                            |theme: &Theme| container::Style {
                                background: Some(theme.colors().background_modifier_hover.into()),
                                ..container::Style::default()
                            }
                        ),
                        container(
                            text(first_line)
                                .size(TOPIC_SIZE)
                                .line_height(Pixels(NAME_LINE_HEIGHT))
                                .wrapping(Wrapping::None)
                                .style(|theme: &Theme| text::Style {
                                    color: Some(theme.colors().text_primary_muted),
                                }),
                        )
                        .width(Fill)
                        .clip(true),
                    ]
                    .spacing(spacing.s2)
                    .align_y(Center)
                });
            let follow = tools.follow.map(|channel| {
                announcements::follow::header_button(Message::Announcements(
                    announcements::Message::OpenFollow(channel),
                ))
            });
            row![icon, name]
                .push(follow)
                .push(topic)
                .spacing(spacing.s2)
                .align_y(Center)
        });

    let members_open = header.members_open;
    let toggle = (header.has_members && thread.is_none()).then(|| {
        let label = if members_open {
            HIDE_MEMBERS
        } else {
            SHOW_MEMBERS
        };
        tool_button(IconName::Users, members_open, Message::ToggleMembers, label)
    });
    let unread = header.chat_unread;
    let chat = chat.map(|open| {
        let button = tool_button(
            IconName::ChatTeardrop,
            open,
            Message::Call(call::Message::ToggleChat),
            &chat_label(open, unread),
        );
        if open || unread == 0 {
            return button;
        }
        // `.heightToggleUnreadBadge`: the count on the button's top-right corner.
        let badge = container(
            text(unread_badge(unread))
                .size(BADGE_TEXT)
                .line_height(Pixels(BADGE_HEIGHT))
                .font(FONT_SANS_BOLD)
                .style(|_: &Theme| text::Style {
                    color: Some(iced::Color::WHITE),
                }),
        )
        .height(BADGE_HEIGHT)
        .padding(Padding {
            left: 4.0,
            right: 4.0,
            ..Padding::ZERO
        })
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().status_danger.into()),
            border: iced::border::rounded(BADGE_HEIGHT / 2.0),
            ..container::Style::default()
        });
        stack![
            button,
            container(badge)
                .width(Fill)
                .height(Fill)
                .align_right(Fill)
                .align_top(Fill)
        ]
        .width(TOOL_BUTTON)
        .height(TOOL_BUTTON)
        .into()
    });

    let call = (!calls.is_empty()).then(|| {
        calls
            .iter()
            .fold(row![].spacing(gap), |buttons, button| {
                buttons.push(tool_button(
                    button.icon,
                    button.in_call,
                    Message::Calls(button.message.clone()),
                    &button.label,
                ))
            })
    });

    let hints = tools.keyboard_hints;
    let pins = tools.pins.map(|open| {
        tool_button_with_keys(
            IconName::PushPin,
            open,
            Message::TogglePins,
            PINS_LABEL,
            tooltip::shown_keys(PINS_KEYS, hints),
        )
    });
    let notification_settings = tools.notification_settings.map(|guild_id| {
        tool_button(
            IconName::Bell,
            false,
            Message::NotificationSettings(super::modals::notification_settings::Message::Open(
                guild_id,
            )),
            "Notification settings",
        )
    });
    let thread_browser = tools.thread_browser.map(|(parent, open)| {
        tool_button(
            IconName::Chats,
            open,
            Message::Threads(threads::Message::OpenBrowser(parent)),
            crumb::THREADS,
        )
    });
    let favorite = favorite.map(|(actor, edit)| {
        let on = !edit.favorite;
        tool_button(
            if on {
                IconName::StarFill
            } else {
                IconName::StarRegular
            },
            on,
            Message::SetFavoriteChannel { actor, edit },
            if on {
                "Remove from Favorite channels"
            } else {
                "Add to Favorite channels"
            },
        )
    });
    let search_width = laid_out_search_width(tools.thread_panel, tools.compact);
    let search_bar = tools.search.map(|query| {
        search::bar::view_width(query, search_width, tools.search_scope).map(Message::Search)
    });
    // Under the client's title bar the inbox is the bar's (#1500).
    let inbox = (!crate::widgets::title_bar::bar_drawn()).then(|| {
        tool_button_with_keys(
            IconName::Inbox,
            tools.inbox_open,
            Message::ToggleInbox,
            INBOX_LABEL,
            tooltip::shown_keys(INBOX_KEYS, hints),
        )
    });
    let dm_buttons = dm.map(|dm| {
        dm.buttons
            .iter()
            .fold(row![].spacing(gap), |buttons, button| {
                buttons.push(tool_button(
                    button.icon,
                    false,
                    Message::Dms(button.message.clone()),
                    button.label,
                ))
            })
    });

    let bar = container(
        row![container(row![].push(left).push(thread_title)).width(Fill).clip(true)]
            .push(call)
            .push(thread_buttons)
            .push(dm_buttons)
            .push(chat)
            // Canonical order, with Pins still adjacent to the member/search tools.
            .push(notification_settings)
            .push(thread_browser)
            .push(favorite)
            .push(pins)
            .push(toggle)
            .push(search_bar)
            .push(update)
            .push(inbox)
            // `--channel-header-gap: var(--spacing-4)`
            .spacing(gap)
            .align_y(Center),
    )
    .width(Fill)
    .height(layout.header_height - 1.0)
    .center_y(layout.header_height - 1.0)
    // `--channel-header-padding-inline: var(--spacing-4)`
    .padding(Padding {
        left: spacing.s4,
        right: spacing.s4,
        ..Padding::ZERO
    })
    .style(skin::surface(Part::ChannelHeaderInner, bar_style));

    framed(Part::ChannelHeader, bar)
}

pub(super) fn bar_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(theme.colors().background_secondary_lighter.into()),
        text_color: Some(theme.colors().text_primary),
        ..container::Style::default()
    }
}

/// `bar` with the line under it, as the header panel `part`. A theme that takes the line away
/// or outlines the panel leaves the line's place, so the header keeps its height.
pub(super) fn framed<'a, M: 'a>(part: Part, bar: impl Into<Element<'a, M>>) -> Element<'a, M> {
    let hidden = crate::theme::view_theme()
        .skin()
        .is_some_and(|skin| skin.hides(Part::FrameDivider) || skin.outlines(part));
    let line = if hidden {
        space().height(1).into()
    } else {
        divider()
    };
    panel(
        part,
        |_: &Theme| container::Style::default(),
        column![bar.into(), line],
    )
}

/// The header of a community's members page (Server administration 28;
/// `GuildMembersPage.tsx` `headerLeftContent`, `GuildMembersPage.module.css`
/// `.headerIcon`, `.headerLabel`): the 20 px users icon in `--text-tertiary` and "Members";
/// no member list toggle, no pins, no search (`ChannelHeader` without a channel), then the
/// update button and the inbox as on every header.
pub fn members_page<'a>(
    inbox_open: bool,
    update: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let layout = DARK.layout;
    let spacing = DARK.spacing;
    let left = row![
        svg(icons::svg(IconName::Users))
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            }),
        text(super::members_page::MEMBERS)
            .size(NAME_SIZE)
            .line_height(Pixels(24.0))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(palette::text::default),
    ]
    .spacing(spacing.s2)
    .align_y(Center);
    let inbox = (!crate::widgets::title_bar::bar_drawn()).then(|| {
        tool_button(
            IconName::Inbox,
            inbox_open,
            Message::ToggleInbox,
            INBOX_LABEL,
        )
    });
    let bar = container(
        row![container(left).width(Fill).clip(true)]
            .push(update)
            .push(inbox)
            .spacing(spacing.s4)
            .align_y(Center),
    )
    .width(Fill)
    .height(layout.header_height - 1.0)
    .center_y(layout.header_height - 1.0)
    .padding(Padding {
        left: spacing.s4,
        right: spacing.s4,
        ..Padding::ZERO
    })
    .style(skin::surface(Part::ChannelHeaderInner, bar_style));
    framed(Part::ChannelHeader, bar)
}

/// `.heightToggleUnreadBadge { height: 0.875rem; font-size: 0.5625rem; font-weight: 700 }`.
const BADGE_HEIGHT: f32 = 14.0;
const BADGE_TEXT: f32 = 9.0;

/// The chat button's label (`CompactCallHeightToggleButton.tsx`): "Hide chat" while it is
/// shown; "Show chat", with the unread messages when there are some.
#[must_use]
pub fn chat_label(open: bool, unread: u32) -> String {
    match (open, unread) {
        (true, _) => call::HIDE_CHAT.to_owned(),
        (false, 0) => call::SHOW_CHAT.to_owned(),
        (false, 1) => "Show chat with 1 unread message".to_owned(),
        (false, n) => format!("Show chat with {n} unread messages"),
    }
}

/// The count on the chat button: "9+" past nine.
#[must_use]
pub fn unread_badge(unread: u32) -> String {
    if unread > 9 {
        "9+".to_owned()
    } else {
        unread.to_string()
    }
}

/// A toolbar button: bright while `on` or hovered.
fn tool_button<'a>(
    icon: IconName,
    on: bool,
    message: Message,
    label: &str,
) -> Element<'a, Message> {
    tool_button_with_keys(icon, on, message, label, None)
}

/// [`tool_button`] whose tooltip shows `keys` under its label.
fn tool_button_with_keys<'a>(
    icon: IconName,
    on: bool,
    message: Message,
    label: &str,
    keys: Option<&[&str]>,
) -> Element<'a, Message> {
    let button = button(
        container(
            svg(icons::svg(icon))
                .width(ICON_SIZE)
                .height(ICON_SIZE)
                .style(move |theme: &Theme, status| svg::Style {
                    color: Some(if on || status == svg::Status::Hovered {
                        theme.colors().text_primary
                    } else {
                        theme.colors().text_primary_muted
                    }),
                }),
        )
        .center(Fill),
    )
    .width(TOOL_BUTTON)
    .height(TOOL_BUTTON)
    .padding(0)
    .on_press(message)
    .style(palette::button::ghost);
    tooltip::tooltip_with_keybind(button, label, keys, Position::Bottom).into()
}
