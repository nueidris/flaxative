//! The "Select friends" modal (`fork:fluxer_app/src/features/channel/components/modals/CreateDMModal.tsx`,
//! `relationship/components/modals/AddFriendsToGroupModal.tsx`,
//! `app/components/shared/FriendSelector.{tsx,module.css}`): a new DM or group DM, or more
//! friends for a group.
//!
//! ```text
//! +----------------------------------------+
//! | Select friends                         |  27.5 rem, the small modal
//! | Choose friends to message.             |
//! | [ (q) Search friends               ]   |
//! | A                                      |  friends by the first letter of their name
//! | (o) ada                          [x]   |  avatar 32 px, name, checkbox
//! | G                                      |
//! | (o) grace                        [ ]   |  at the cap the others are dimmed
//! |                  [Cancel] [Create DM]  |  "Create DM" for one, "Create group DM" else
//! +----------------------------------------+
//! ```
//!
//! Who is listed, who is picked and how many may be (the cap less the user for a new group,
//! the free places of a group) are the store's (`selectors::friend_picker`); the search is
//! the window's.

use flaxative_core::selectors::members::status_of;
use flaxative_core::selectors::{FriendPickerModel, FriendRow, friend_picker};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, UserAction};
use fluxer_proto::{Snowflake, UserStatus};
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, Space, button, checkbox, column, container, row, scrollable, svg, text,
};
use iced::{Center, Fill, Padding, Pixels, border};

use super::super::media::{self, Animate};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::text_input::input;
use crate::widgets::{avatar, modal};

/// `SELECT_FRIENDS_DESCRIPTOR`.
pub const TITLE: &str = "Select friends";
/// `CHOOSE_FRIENDS_TO_MESSAGE_DESCRIPTOR`: the subtitle of a new DM.
pub const SUBTITLE: &str = "Choose friends to message.";
/// `SEARCH_FRIENDS_DESCRIPTOR`.
pub const SEARCH: &str = "Search friends";
/// The buttons (`CreateDMModalUtils.tsx:231-239`, `AddFriendsToGroupModal.tsx:84`).
pub const CREATE_DM: &str = "Create DM";
pub const CREATE_GROUP_DM: &str = "Create group DM";
pub const ADD: &str = "Add";
pub const CANCEL: &str = "Cancel";
/// `NO_FRIENDS_FOUND_DESCRIPTOR` and `YOU_HAVE_NO_FRIENDS_YET_DESCRIPTOR`.
pub const NO_FRIENDS_FOUND: &str = "No friends found";
pub const NO_FRIENDS_YET: &str = "You have no friends yet";

/// `.root.small { width: 27.5rem }`.
pub const WIDTH: f32 = 440.0;
/// The list's height: the modal is as high as the window allows in the original; here it
/// keeps a fixed list of eight rows.
const LIST_HEIGHT: f32 = 384.0;
/// `.layout { padding: 1rem }`, `.layout.header { gap: 0.875rem }`.
const PADDING: f32 = 16.0;
const HEADER_GAP: f32 = 14.0;
/// `Modal.Header`'s title: 1.25 rem semibold.
const TITLE_SIZE: f32 = 20.0;
const SUBTITLE_SIZE: f32 = 14.0;
/// `.friendButton { padding: 0.5rem 1rem }`, its hover tint inset by `--spacing-2`.
const FRIEND_PADDING: Padding = Padding {
    top: 8.0,
    right: 8.0,
    bottom: 8.0,
    left: 8.0,
};
const FRIEND_INSET: f32 = 8.0;
/// `.friendInfo { gap: 0.75rem }`; the avatar is 32 px.
const FRIEND_GAP: f32 = 12.0;
const FRIEND_AVATAR: f32 = 32.0;
/// `.groupLetter { font-size: 0.875rem; font-weight: 600; padding: 0 1rem; margin-bottom: 0.5rem }`.
const LETTER_SIZE: f32 = 14.0;
/// `.groupsContainer { gap: 1rem }`, `.friendsList { gap: 0.0625rem }`.
const GROUP_GAP: f32 = 16.0;
/// `.friendButtonDisabled { opacity: 0.5 }`.
const DISABLED_ALPHA: f32 = 0.5;
/// The search field's glyph: 1.25 rem.
const SEARCH_ICON: f32 = 20.0;

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Query(String),
    /// A friend's row: pick them, or unpick them.
    Toggle(Snowflake),
    Cancel,
    /// "Create DM", "Create group DM" or "Add".
    Submit,
}

/// What the modal is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A new DM or group DM.
    Create,
    /// More friends for this group.
    Add(Snowflake),
}

/// One friend, with whether they can be picked now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendModel {
    pub row: FriendRow,
    pub status: UserStatus,
    /// Picked already, or there is room for one more.
    pub enabled: bool,
}

/// The friends whose names start with the same letter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LetterGroup {
    pub letter: String,
    pub friends: Vec<FriendModel>,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerModel {
    pub mode: Mode,
    pub query: String,
    pub groups: Vec<LetterGroup>,
    /// "No friends found" or "You have no friends yet" when nobody is listed.
    pub empty: Option<&'static str>,
    pub selected: Vec<Snowflake>,
    pub max: u32,
    /// The main button's label.
    pub button: &'static str,
    /// The main button can be pressed: somebody is picked.
    pub can_submit: bool,
}

/// The label of the main button for `count` picked friends (`buttonText`): "Create DM" for
/// one, "Create group DM" for none or several; "Add" in a group.
#[must_use]
pub fn button_label(mode: Mode, count: usize) -> &'static str {
    match (mode, count) {
        (Mode::Add(_), _) => ADD,
        (Mode::Create, 1) => CREATE_DM,
        (Mode::Create, _) => CREATE_GROUP_DM,
    }
}

/// The modal while the store has it open (`app.chat.dms.picker`), for the search `query`.
#[must_use]
pub fn model(app: &App, query: &str) -> Option<PickerModel> {
    let picker = app.chat.dms.picker.as_ref()?;
    let mode = picker.channel_id.map_or(Mode::Create, Mode::Add);
    let FriendPickerModel {
        friends,
        selected,
        max,
    } = friend_picker(app, query);
    let room = selected.len() < max as usize;
    let mut groups: Vec<LetterGroup> = Vec::new();
    for row in friends {
        let letter: String = row
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_default();
        let friend = FriendModel {
            status: status_of(app, row.user_id),
            enabled: row.selected || room,
            row,
        };
        match groups.iter_mut().find(|group| group.letter == letter) {
            Some(group) => group.friends.push(friend),
            None => groups.push(LetterGroup {
                letter,
                friends: vec![friend],
            }),
        }
    }
    groups.sort_by(|a, b| a.letter.cmp(&b.letter));
    let empty = groups.is_empty().then_some(if query.trim().is_empty() {
        NO_FRIENDS_YET
    } else {
        NO_FRIENDS_FOUND
    });
    Some(PickerModel {
        mode,
        query: query.to_owned(),
        groups,
        empty,
        button: button_label(mode, selected.len()),
        can_submit: !selected.is_empty(),
        selected,
        max,
    })
}

/// Applies `message` to the search and says what the store has to be told.
pub fn update(query: &mut String, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Query(text) => {
            *query = text;
            Vec::new()
        }
        // `handleToggle`: the search is cleared with every pick.
        Message::Toggle(user_id) => {
            query.clear();
            vec![UserAction::ToggleFriendPick(user_id)]
        }
        Message::Cancel => {
            query.clear();
            vec![UserAction::CloseFriendPicker]
        }
        Message::Submit => {
            let Some(picker) = app.chat.dms.picker.as_ref() else {
                return Vec::new();
            };
            if picker.selected.is_empty() {
                return Vec::new();
            }
            query.clear();
            vec![match picker.channel_id {
                None => UserAction::CreateDm {
                    recipients: picker.selected.clone(),
                },
                Some(channel_id) => UserAction::AddRecipients {
                    channel_id,
                    users: picker.selected.clone(),
                },
            }]
        }
    }
}

/// The URLs of the friends' avatars, to request while the modal is open.
#[must_use]
pub fn avatars(model: &PickerModel) -> Vec<flaxative_core::Avatar> {
    model
        .groups
        .iter()
        .flat_map(|group| group.friends.iter().map(|friend| friend.row.avatar.clone()))
        .collect()
}

/// The modal card.
pub fn view<'a>(model: &PickerModel, media: &media::State) -> Element<'a, Message> {
    let title = text(TITLE)
        .size(TITLE_SIZE)
        .line_height(Pixels(24.0))
        .font(FONT_SANS_SEMIBOLD);
    let subtitle = (model.mode == Mode::Create).then(|| {
        text(SUBTITLE)
            .size(SUBTITLE_SIZE)
            .line_height(Pixels(20.0))
            .style(palette::text::muted)
    });
    let search = row![
        svg(icons::svg(IconName::MagnifyingGlass))
            .width(SEARCH_ICON)
            .height(SEARCH_ICON)
            .style(palette::svg::icon_muted),
        input(SEARCH, &model.query)
            .on_input(Message::Query)
            .width(Fill),
    ]
    .spacing(8)
    .align_y(Center);
    let header = column![title]
        .push(subtitle)
        .push(search)
        .spacing(HEADER_GAP);

    let body: Element<'a, Message> = match model.empty {
        Some(empty) => container(text(empty).size(16).style(palette::text::muted))
            .center_x(Fill)
            .center_y(LIST_HEIGHT)
            .into(),
        None => scrollable(
            model
                .groups
                .iter()
                .fold(Column::new().spacing(GROUP_GAP), |list, group| {
                    list.push(letter_group(group, media))
                }),
        )
        .height(LIST_HEIGHT)
        .into(),
    };
    let footer = row![
        Space::new().width(Fill),
        crate::widgets::button::secondary(CANCEL).on_press(Message::Cancel),
        crate::widgets::button::primary(model.button)
            .width(iced::Length::Shrink)
            .on_press_maybe(model.can_submit.then_some(Message::Submit)),
    ]
    .spacing(8)
    .align_y(Center);

    container(
        column![
            container(header).padding(PADDING),
            container(body).padding(Padding {
                left: 0.0,
                right: 0.0,
                ..Padding::ZERO
            }),
            container(footer).padding(PADDING),
        ]
        .width(Fill),
    )
    .width(WIDTH)
    .style(crate::screens::main::message_actions::confirm::card_style)
    .on_glass(Part::Modal, modal::RADIUS)
}

fn letter_group<'a>(group: &LetterGroup, media: &media::State) -> Element<'a, Message> {
    let letter = container(
        text(group.letter.clone())
            .size(LETTER_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(palette::text::muted),
    )
    .padding(Padding {
        left: 16.0,
        right: 16.0,
        bottom: 8.0,
        top: 0.0,
    });
    group
        .friends
        .iter()
        .fold(Column::new().push(letter).spacing(1), |list, friend| {
            list.push(friend_row(friend, media))
        })
        .into()
}

fn friend_row<'a>(friend: &FriendModel, media: &media::State) -> Element<'a, Message> {
    let alpha = if friend.enabled { 1.0 } else { DISABLED_ALPHA };
    let selected = friend.row.selected;
    let picture = avatar::view_on(
        media.avatar(&friend.row.avatar, Animate::No),
        FRIEND_AVATAR,
        Some(friend.status.clone()),
        crate::theme::view_color(|colors| colors.background_secondary),
    );
    let name = container(
        text(friend.row.name.clone())
            .size(16)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary.scale_alpha(alpha)),
            }),
    )
    .width(Fill)
    .clip(true);
    let check = checkbox(selected).style(palette::checkbox::default);
    let content = row![picture, name, check]
        .spacing(FRIEND_GAP)
        .align_y(Center);
    let user_id = friend.row.user_id;
    container(
        button(content)
            .width(Fill)
            .padding(FRIEND_PADDING)
            .on_press_maybe(friend.enabled.then_some(Message::Toggle(user_id)))
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: (selected || (hovered && alpha >= 1.0))
                        .then(|| colors.background_modifier_hover.into()),
                    text_color: colors.text_primary,
                    border: border::rounded(theme.tokens().radii.md),
                    ..button::Style::default()
                }
            }),
    )
    .padding(Padding {
        left: FRIEND_INSET,
        right: FRIEND_INSET,
        ..Padding::ZERO
    })
    .into()
}
