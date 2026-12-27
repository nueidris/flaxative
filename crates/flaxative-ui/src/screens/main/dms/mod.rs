//! DMs and group DMs (Text chat spec §3.7, §9.8): the DM list of the sidebar
//! (`fork:fluxer_app/src/features/channel/components/direct_message/{DirectMessageList,DMListItem}.tsx`,
//! `DirectMessageList.module.css`), the pictures of DMs and groups ([`picture`], with the
//! group avatar cluster of #207), the header's DM buttons (`ChannelHeader.tsx:539-570`,
//! `1071-1088`), the group DM member list (`ChannelMembers.tsx:533-570`), and the modals
//! and sections of the submodules: the "Select friends" modal ([`friend_picker`]), the
//! group settings ([`group_settings`]) and the welcome at the top of a DM ([`welcome`]).
//!
//! ```text
//! | Direct messages        + |   the section header and "Create DM"
//! | (o) ada            x     |   2.625 rem rows: 32 px picture, name, subtext; the X on hover
//! |(oo) Weekend plans        |   a group: the cluster, "3 members"
//! |     3 members            |
//! ```
//!
//! What the store decides (the rows, who may be picked, the welcome) comes from the
//! selectors of `flaxative_core::selectors::sidebar`; what is typed into the modals is
//! view-local state ([`State`]).

pub mod animated_crop;
pub mod friend_picker;
pub mod group_settings;
pub mod notes;
pub mod welcome;

use flaxative_core::selectors::members::{display_name, status_of};
use flaxative_core::selectors::{DmAvatar, DmRowModel, dm_list, dm_row};
use flaxative_core::settings::accessibility::DmPreviewText;
use flaxative_core::theme_css::Part;
use flaxative_core::{App, UserAction};
use fluxer_proto::models::RelationshipType;
use fluxer_proto::{ChannelType, Snowflake, UserStatus};
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, button, column, container, mouse_area, opaque, row, space, stack, svg, text,
};
use iced::{Center, Color, Fill, Padding, Pixels, border};

use super::media::{self, Animate, Hovered};
use super::model::{MemberGroupModel, MemberModel, group_dm_color};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::theme::skin::{self, row_states};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::emoji_text;
use crate::widgets::panel::moving;
use crate::widgets::tag_chip::{self, ChipSize};
use crate::widgets::{avatar, group_avatar};

/// `CREATE_DM_DESCRIPTOR` (the "+" of the section header, `DirectMessageList.tsx:98-101`).
pub const CREATE_DM: &str = "Create DM";
/// The DM list's section header (`DirectMessageList.tsx:649`).
pub const DIRECT_MESSAGES: &str = "Direct messages";
/// `PINNED_MESSAGES_DESCRIPTOR` (`ChannelPinsButton.tsx:24`).
pub const PINNED_MESSAGES: &str = "Pinned messages";
/// `CREATE_GROUP_DM_DESCRIPTOR` and `ADD_FRIENDS_TO_GROUP_DESCRIPTOR`
/// (`channel_header/shared.ts:48-53`).
pub const CREATE_GROUP_DM: &str = "Create group DM";
pub const ADD_FRIENDS_TO_GROUP: &str = "Add friends to group";
/// `ONLINE_DESCRIPTOR` and `OFFLINE_DESCRIPTOR` of the group DM member list.
pub const ONLINE: &str = "Online";
pub const OFFLINE: &str = "Offline";

/// `.dmItem { height: 2.625rem }`.
pub const ROW_HEIGHT: f32 = 42.0;
/// The picture of a row: 32 px (`DMListItem.tsx:526-537`).
pub const ROW_AVATAR: f32 = 32.0;
/// `.dmItem { padding-inline: 0.5rem }`.
const ROW_PADDING: f32 = 8.0;
/// `.dmItemContent { gap: 0.75rem }`.
const ROW_GAP: f32 = 12.0;
/// Rows sit 8 px from the sidebar's edges, as the channel rows do.
const ROW_MARGIN: f32 = 8.0;
/// `.dmChannelList { gap: 0.0625rem }`.
const ROW_SPACING: f32 = 1.0;
/// `.dmItemName { font-size: 1rem; line-height: 1.25rem; font-weight: 500 }`.
const NAME_SIZE: f32 = 16.0;
const NAME_LINE_HEIGHT: f32 = 20.0;
/// `.dmItemSubtext { font-size: 0.6875rem; line-height: 1rem }`; the members line is
/// `0.875rem` high (`.dmItemMembersSubtext`).
const SUBTEXT_SIZE: f32 = 11.0;
const MEMBERS_LINE_HEIGHT: f32 = 14.0;
/// `.dmItemSubtext { line-height: 1rem }`: the message preview's line.
const PREVIEW_LINE_HEIGHT: f32 = 16.0;
/// `.dmItemSubtext { color: color-mix(in srgb, var(--text-primary-muted) 85%, transparent) }`.
const SUBTEXT_ALPHA: f32 = 0.85;
/// `.dmItemCloseButton { height: 1.5rem; width: 1.5rem }`, its X `.iconSize4` (1 rem).
const CLOSE_BUTTON: f32 = 24.0;
const CLOSE_ICON: f32 = 16.0;
/// `.dmItemUnreadIndicator { width: 0.5rem }`, half of it inside the sidebar.
const UNREAD_PILL_WIDTH: f32 = 4.0;
const UNREAD_PILL_HEIGHT: f32 = 8.0;
/// `.dmSectionHeader { margin: 0.5rem 0; padding-inline: 0.5rem }`.
const HEADER_PADDING: Padding = Padding {
    top: 8.0,
    right: ROW_MARGIN + 8.0,
    bottom: 8.0,
    left: ROW_MARGIN + 8.0,
};
/// `.dmSectionHeaderLabel { font-size: 0.8125rem; line-height: 1rem; font-weight: 500 }`.
const HEADER_SIZE: f32 = 13.0;
const HEADER_LINE_HEIGHT: f32 = 16.0;
/// `.dmCreateButton { height: 1rem; width: 1rem }`.
const CREATE_BUTTON: f32 = 16.0;
/// The people glyph of a group with nobody else: half the picture (`GroupDMAvatar.tsx:340-364`).
const GROUP_GLYPH_RATIO: f32 = 0.5;

/// What the user did in the DM list, the DM header, the welcome or the DM modals.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The "+" of the DM list: the "Select friends" modal for a new DM or group.
    CreateDm,
    /// The X of a DM list row: close the DM, or leave the group.
    Close(Snowflake),
    /// The header's pins button.
    OpenPins(Snowflake),
    /// "Create group DM" of a DM's header: the "Select friends" modal with the other user
    /// picked.
    CreateGroupWith(Snowflake),
    /// "Add friends to group" of a group's header or welcome.
    AddFriends(Snowflake),
    /// "Edit group" of a group's welcome: its settings.
    EditGroup(Snowflake),
    /// Something happened in the "Select friends" modal.
    Picker(friend_picker::Message),
    /// Something happened in the group settings modal.
    Settings(group_settings::Message),
    /// Something happened with the personal notes entry, its menu or the purge confirm.
    Notes(notes::Message),
    /// A friend button of a DM's welcome (Daily use 33); the main screen applies Shift.
    Friend(flaxative_core::social::FriendButton),
    /// The picked group icon was read for its preview (#383) and its crop (Daily use 37a):
    /// the file's id and its bytes, `None` when it could not be read.
    IconRead {
        file_id: u64,
        bytes: Option<std::sync::Arc<Vec<u8>>>,
    },
}

/// What is typed into the DM modals: the window's, not the store's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The search of the "Select friends" modal.
    pub query: String,
    /// The group settings modal, while it is open.
    pub settings: Option<group_settings::Form>,
    /// The personal notes entry's menu and purge confirm.
    pub notes: notes::State,
    /// The preview of the group icon picked in the settings (#383): the picked file's id
    /// and its picture once read.
    pub icon_preview: Option<(u64, Option<iced::widget::image::Handle>)>,
}

/// The picked group icon to read for its preview: the file's id and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconRequest {
    pub file_id: u64,
    pub path: std::path::PathBuf,
}

impl State {
    /// The picked group icon to read, once per picked file, while the group settings are
    /// open (the shell reads it with the injected `SoundFileReader` and answers with
    /// [`Message::IconRead`]). Only a file on disk is read: a group icon comes from the open
    /// dialog.
    pub fn take_icon_request(&mut self, app: &App) -> Option<IconRequest> {
        let form = self.settings.as_ref()?;
        let pick = app
            .chat
            .dms
            .icon
            .as_ref()
            .filter(|pick| pick.channel_id == form.channel_id)?;
        if self
            .icon_preview
            .as_ref()
            .is_some_and(|(id, _)| *id == pick.file.id)
        {
            return None;
        }
        let flaxative_core::chat::port::FileSource::Path(path) = &pick.file.source else {
            return None;
        };
        self.icon_preview = Some((pick.file.id, None));
        Some(IconRequest {
            file_id: pick.file.id,
            path: path.clone(),
        })
    }

    /// The preview of the picked icon, once read.
    #[must_use]
    pub fn icon_picture(&self, app: &App) -> Option<&iced::widget::image::Handle> {
        let (id, picture) = self.icon_preview.as_ref()?;
        let pick = app.chat.dms.icon.as_ref()?;
        (pick.file.id == *id).then_some(picture.as_ref()).flatten()
    }
}

/// Applies `message` to the view-local state and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::CreateDm => {
            state.query.clear();
            vec![UserAction::OpenFriendPicker(None)]
        }
        // The X closes a 1:1 DM at once and leaves a group asking first, as the
        // original's (`useDMListItemHandlers.tsx:132-150`, #383); only the menu's
        // "Close DM" asks before closing (Daily use 18).
        Message::Close(channel_id) => {
            let group = app
                .channels
                .by_id
                .get(&channel_id)
                .is_some_and(|channel| channel.r#type == ChannelType::GroupDm);
            if group {
                vec![UserAction::LeaveGroup {
                    channel_id,
                    silent: false,
                    confirmed: false,
                }]
            } else {
                vec![UserAction::CloseDm {
                    channel_id,
                    confirmed: true,
                }]
            }
        }
        Message::OpenPins(channel_id) => vec![UserAction::OpenPins(channel_id)],
        Message::CreateGroupWith(user_id) => {
            state.query.clear();
            vec![
                UserAction::OpenFriendPicker(None),
                UserAction::ToggleFriendPick(user_id),
            ]
        }
        Message::AddFriends(channel_id) => {
            state.query.clear();
            vec![UserAction::OpenFriendPicker(Some(channel_id))]
        }
        Message::EditGroup(channel_id) => {
            state.settings = group_settings::Form::open(app, channel_id);
            Vec::new()
        }
        Message::Picker(message) => friend_picker::update(&mut state.query, message, app),
        Message::Settings(message) => group_settings::update(&mut state.settings, message, app),
        Message::Notes(message) => notes::update(&mut state.notes, message),
        // The main screen applies the button with the window's Shift.
        Message::Friend(_) => Vec::new(),
        Message::IconRead { file_id, bytes } => {
            if state
                .icon_preview
                .as_ref()
                .is_some_and(|(id, _)| *id == file_id)
            {
                let picture = bytes
                    .as_ref()
                    .map(|bytes| iced::widget::image::Handle::from_bytes(bytes.as_ref().clone()));
                state.icon_preview = Some((file_id, picture));
                // The picture opens the crop step (Daily use 37a).
                if let Some(form) = state.settings.as_mut() {
                    group_settings::picked_read(
                        form,
                        app,
                        file_id,
                        bytes.as_deref().map(Vec::as_slice),
                    );
                }
            }
            Vec::new()
        }
    }
}

/// The rows of the DM list, in its order (`dm_list`).
#[must_use]
pub fn rows(app: &App) -> Vec<DmRowModel> {
    dm_list(app)
        .iter()
        .filter_map(|channel| dm_row(app, channel.id))
        .collect()
}

/// The colour behind the picture of a DM's or a member's row: the sidebar, with the selected
/// or hovered row's tint over it (the cut-outs of the cluster and the dot's surround are
/// painted in it).
#[must_use]
pub fn row_backdrop(selected: bool, hovered: bool) -> Color {
    let theme = crate::theme::view_theme();
    let sidebar = theme.colors().background_secondary;
    palette::row_tint(&theme, selected, hovered).map_or(sidebar, |tint| skin::over(tint, sidebar))
}

/// The picture of a DM or group at `size` on a surface of colour `backdrop`: the user's
/// avatar with presence, the group's icon, its avatar cluster, or (a group with nobody
/// else) a disc in the group's accent colour with the people glyph.
pub fn picture<'a, M: 'a>(
    channel_id: Snowflake,
    avatar: &DmAvatar,
    status: Option<UserStatus>,
    size: f32,
    backdrop: Color,
    media: &media::State,
    animate: Animate,
) -> Element<'a, M> {
    picture_typing(
        channel_id, avatar, status, size, backdrop, media, animate, false,
    )
}

/// [`picture`] with the status dot turned into the typing pill while `typing` (the DM
/// list's rows, `DMListItem.tsx` `isTyping`, #383): a DM's pill shows whatever the status,
/// a group's only while it has one (`GroupDMAvatar`).
#[allow(clippy::too_many_arguments, reason = "the picture's parts")]
pub fn picture_typing<'a, M: 'a>(
    channel_id: Snowflake,
    avatar: &DmAvatar,
    status: Option<UserStatus>,
    size: f32,
    backdrop: Color,
    media: &media::State,
    animate: Animate,
    typing: bool,
) -> Element<'a, M> {
    match avatar {
        DmAvatar::User(picture) => avatar::view_typing(
            media.avatar(picture, animate),
            size,
            status,
            backdrop,
            typing,
        ),
        DmAvatar::GroupIcon(icon) => {
            let source = media
                .image(icon, Animate::No)
                .map_or(avatar::Source::Placeholder, avatar::Source::Image);
            let typing = typing && status.is_some();
            avatar::view_typing(source, size, status, backdrop, typing)
        }
        DmAvatar::Cluster(members) if !members.is_empty() => group_avatar::view_typing(
            members
                .iter()
                .map(|member| media.avatar(member, Animate::No))
                .collect(),
            size,
            status,
            backdrop,
            typing,
        ),
        DmAvatar::Cluster(_) => {
            let accent = palette::server_color(group_dm_color(channel_id));
            let glyph = size * GROUP_GLYPH_RATIO;
            container(
                svg(icons::svg(IconName::Users))
                    .width(glyph)
                    .height(glyph)
                    .style(|_theme: &Theme, _| svg::Style {
                        color: Some(Color::WHITE),
                    }),
            )
            .center(size)
            .style(move |_theme: &Theme| container::Style {
                background: Some(accent.into()),
                border: border::rounded(size / 2.0),
                ..container::Style::default()
            })
            .into()
        }
    }
}

/// The DM list's selected row: the selected DM, but none while the friends page covers it
/// (`friends_shown`), so that "Friends" is the selected entry (`isFriendsTab`, #633).
#[must_use]
pub fn list_selection(app: &App, friends_shown: bool) -> Option<Snowflake> {
    app.ui.selected_channel.filter(|_| !friends_shown)
}

/// The DM list: the personal notes entry (when there are notes), the "Direct messages"
/// header with "Create DM", then a row per DM.
pub fn list<'a>(
    rows: &[DmRowModel],
    notes: Option<&notes::NotesEntry>,
    selected: Option<Snowflake>,
    media: &media::State,
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, super::Message> {
    list_by(
        None,
        rows,
        custom_line,
        |_| None,
        notes,
        selected,
        media,
        names,
    )
}

/// [`list`] with each 1:1 DM's game (Game activity spec §9.1, `status_popout::dm_line`) and,
/// as "DM message previews" says, its last message (Settings spec §10.1, [`preview`]).
pub fn list_in<'a>(
    app: &App,
    rows: &[DmRowModel],
    notes: Option<&notes::NotesEntry>,
    selected: Option<Snowflake>,
    media: &media::State,
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, super::Message> {
    list_by(
        Some(app),
        rows,
        |model| super::status_popout::dm_line(app, model.channel_id),
        |model| preview(app, model),
        notes,
        selected,
        media,
        names,
    )
}

/// The preview under a 1:1 DM's name (`DMListItem.tsx:233-294`), as "DM message previews"
/// says (`flaxative_core::settings::accessibility::dm_preview`): the last message loaded, "You: "
/// or its author's name first, its Markdown drawn on one line ([`preview_content`], which
/// masks invite links while streaming privacy hides them, #1244), "Sent an attachment" for
/// files alone, a poll's question, a system message as its row writes it. Group DMs show none.
///
/// Like the original, it is the newest message known (`Messages.getCachedMessages(channel.id)
/// ?.newest()`, `DMListItem.tsx:149`; `flaxative_core::Messages::newest`): `READY` and the DM
/// payloads carry only `last_message_id` (#1229), so it comes from the DM's loaded history,
/// a live message, a rest of 220 ms on the row, or the preload the store asks for while
/// previews are shown (#1259). The row's height does not change when it arrives.
#[must_use]
pub fn preview(app: &App, model: &DmRowModel) -> Option<DmPreviewText> {
    use flaxative_core::settings::accessibility::{DmLastMessage, dm_preview};
    let mode =
        flaxative_core::selectors::settings_pages::accessibility(app).dm_message_preview_mode;
    let channel = app.channels.by_id.get(&model.channel_id)?;
    if channel.r#type != ChannelType::Dm {
        return None;
    }
    let me = app.session.user().map(|me| me.id);
    let last = app.messages.newest(model.channel_id);
    let author = last.map(|message| display_name(app, message.author.id, None));
    let system = last
        .filter(|message| {
            !matches!(
                message.r#type,
                fluxer_proto::MessageType::Default | fluxer_proto::MessageType::Reply
            )
        })
        .and_then(|message| {
            crate::widgets::message_content::system::model(app, message, None)
                .map(|system| system.text())
        });
    let poll = last.and_then(flaxative_core::chat::poll_summary);
    let last = match (last, author.as_deref(), system.as_deref()) {
        (None, _, _) | (Some(_), None, _) => DmLastMessage::None,
        (Some(_), Some(_), Some(text)) => DmLastMessage::System(text),
        (Some(message), Some(author), None) => {
            let mine = me == Some(message.author.id);
            if message.content.is_empty() && !message.attachments.is_empty() {
                DmLastMessage::Attachments { mine, author }
            } else {
                DmLastMessage::Text {
                    mine,
                    author,
                    content: poll.as_deref().unwrap_or(&message.content),
                }
            }
        }
    };
    dm_preview(mode, model.unread, last)
}

/// The text of a DM row's message preview as drawn: the message's Markdown on one line, its
/// line breaks as spaces (`SafeMarkdown` in `RESTRICTED_INLINE_REPLY`, `DMListItem.tsx:
/// 255-276`, `TextRenderer.tsx:12-14`), as the reply line draws it. While streaming privacy
/// masks invite links, each one (bare, `<url>` or `[label](url)`) reads "Invite link masked
/// while sharing" first (`rich_text::mask_invite_urls`, #1244), the Markdown around it
/// intact. The one function that makes the preview text the row draws (#1229).
#[must_use]
pub fn preview_content(app: &App, text: &str) -> Vec<fluxer_markdown_parser::Node> {
    let masked = crate::widgets::rich_text::mask_invite_urls(app, text);
    let text = masked.as_deref().unwrap_or(text);
    crate::widgets::rich_text::parse_message(&text.replace(['\n', '\r'], " "))
}

/// A row's line from its model alone: the custom status.
fn custom_line(model: &DmRowModel) -> Option<super::status_popout::RowLine> {
    super::status_popout::RowLine::of(model.custom_status.clone(), None)
}

#[allow(
    clippy::too_many_arguments,
    reason = "the list's parts, passed through"
)]
fn list_by<'a>(
    app: Option<&App>,
    rows: &[DmRowModel],
    line: impl Fn(&DmRowModel) -> Option<super::status_popout::RowLine>,
    previews: impl Fn(&DmRowModel) -> Option<DmPreviewText>,
    notes: Option<&notes::NotesEntry>,
    selected: Option<Snowflake>,
    media: &media::State,
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, super::Message> {
    let header = row![
        text(DIRECT_MESSAGES)
            .size(HEADER_SIZE)
            .line_height(Pixels(HEADER_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .width(Fill)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
        crate::widgets::tooltip::tooltip_for(
            button(
                svg(icons::svg(IconName::Plus))
                    .width(CREATE_BUTTON)
                    .height(CREATE_BUTTON)
                    .style(|theme: &Theme, status| svg::Style {
                        color: Some(if status == svg::Status::Hovered {
                            theme.colors().text_primary
                        } else {
                            theme.colors().text_primary_muted
                        }),
                    }),
            )
            .padding(0)
            .width(CREATE_BUTTON)
            .height(CREATE_BUTTON)
            .on_press(super::Message::Dms(Message::CreateDm))
            .style(|_theme: &Theme, _status| button::Style::default()),
            CREATE_DM,
            iced::widget::tooltip::Position::Top,
        ),
    ]
    .align_y(Center);
    let list = rows
        .iter()
        .fold(Column::new().spacing(ROW_SPACING), |list, model| {
            let hovered = media.is_hovered(Hovered::Dm(model.channel_id));
            list.push(row_view_with(
                app,
                model,
                line(model).as_ref(),
                previews(model).as_ref(),
                selected == Some(model.channel_id),
                hovered,
                media,
                names,
            ))
        });
    let pending = app.map_or(0, flaxative_core::social::pending_requests);
    column![friends_entry(selected.is_none(), pending)]
        .push(notes.map(notes::entry_view))
        // Keep Friends and Personal notes reachable while browsing long lists.
        .push(iced::widget::scrollable(column![
            container(header).padding(HEADER_PADDING),
            list,
        ]).style(palette::scrollable::fade_idle).width(Fill).height(Fill))
        .into()
}

/// One row of the DM list. The pointer over it plays the avatar, shows the X and tints the
/// row (`Hovered::Dm`).
pub fn row_view<'a>(
    model: &DmRowModel,
    selected: bool,
    hovered: bool,
    media: &media::State,
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, super::Message> {
    row_view_with(
        None,
        model,
        custom_line(model).as_ref(),
        None,
        selected,
        hovered,
        media,
        names,
    )
}

/// [`row_view`] with the line under the name `line` says (`status_popout::dm_line`: the
/// custom status, or the game when there is none, with the controller icon at the row's
/// end when there are both; Game activity spec §9.1), or the message `preview` in its place
/// (`!messagePreview && <CustomStatusDisplay>`, `DMListItem.tsx:418`); a preview's Markdown
/// is drawn with `app`'s names.
#[allow(clippy::too_many_arguments, reason = "the row's parts")]
pub fn row_view_with<'a>(
    app: Option<&App>,
    model: &DmRowModel,
    line: Option<&super::status_popout::RowLine>,
    preview: Option<&DmPreviewText>,
    selected: bool,
    hovered: bool,
    media: &media::State,
    names: Option<&EmojiImages<'_>>,
) -> Element<'a, super::Message> {
    let channel_id = model.channel_id;
    let bright = selected || hovered || model.unread;
    let muted = model.muted;
    let picture = picture_typing(
        channel_id,
        &model.avatar,
        model.status.clone(),
        ROW_AVATAR,
        row_backdrop(selected, hovered),
        media,
        Animate::hovered_if(hovered),
        model.typing,
    );
    // The other user's community tag after the name (#1530), in a one-to-one DM: the name
    // is cut first, and the chip dropped when it cannot fit. The name stays the emoji text
    // (its emoji pictures, on one line, #1363), cut with an ellipsis to the room it is given.
    let name: Element<'a, super::Message> =
        match app.and_then(|app| dm_chip(app, channel_id, media)) {
            Some(art) => {
                let pieces = emoji_text::pieces(&model.name, names);
                tag_chip::name_line(
                    model.name.clone(),
                    FONT_SANS_MEDIUM,
                    NAME_SIZE,
                    NAME_LINE_HEIGHT,
                    Some(art),
                    ChipSize::Dense,
                    |theme: &Theme| theme.colors().background_secondary,
                    |guild_id, bounds| super::Message::OpenTagCard { guild_id, bounds },
                    move |_, _| {
                        emoji_text::EmojiText::new(pieces.clone())
                            .size(NAME_SIZE)
                            .line_height(NAME_LINE_HEIGHT)
                            .font(FONT_SANS_MEDIUM)
                            .width(Fill)
                            .style(move |theme: &Theme| text::Style {
                                color: Some(row_text_color(theme, bright, muted)),
                            })
                            .into()
                    },
                )
            }
            None => emoji_text::name(&model.name, names)
                .size(NAME_SIZE)
                .line_height(NAME_LINE_HEIGHT)
                .font(FONT_SANS_MEDIUM)
                .into(),
        };
    // A DM's custom status (`DMListItem.tsx:418-441`, `.dmItemCustomStatus`, Daily use 32);
    // the members line of a group.
    let line_color =
        move |theme: &Theme| row_text_color(theme, bright, muted).scale_alpha(SUBTEXT_ALPHA);
    let line = line.filter(|_| preview.is_none());
    let game = super::status_popout::row_game_icon(line, line_color);
    let subtext: Option<Element<'a, super::Message>> = match (preview, line) {
        (Some(preview), _) => Some(preview_view(app, channel_id, preview, names, line_color)),
        (None, Some(line)) => Some(super::status_popout::row_line_view(
            line,
            names.copied(),
            line_color,
        )),
        (None, None) => model.subtext.clone().map(|subtext| {
            text(subtext)
                .size(SUBTEXT_SIZE)
                .line_height(Pixels(MEMBERS_LINE_HEIGHT))
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
                .style(move |theme: &Theme| text::Style {
                    color: Some(row_text_color(theme, bright, muted).scale_alpha(SUBTEXT_ALPHA)),
                })
                .into()
        }),
    };
    let info = container(column![name].push(subtext))
        .width(Fill)
        .clip(true);
    let close: Element<'a, super::Message> = if hovered {
        button(
            container(
                svg(icons::svg(IconName::X))
                    .width(CLOSE_ICON)
                    .height(CLOSE_ICON)
                    .style(move |theme: &Theme, _| svg::Style {
                        color: Some(row_color(theme, true)),
                    }),
            )
            .center(CLOSE_BUTTON),
        )
        .padding(0)
        .width(CLOSE_BUTTON)
        .height(CLOSE_BUTTON)
        .on_press(super::Message::Dms(Message::Close(channel_id)))
        .style(|_theme: &Theme, _status| button::Style::default())
        .into()
    } else {
        space().width(CLOSE_BUTTON).height(CLOSE_BUTTON).into()
    };
    let content = row![picture, info]
        .push(game)
        .push(close)
        .spacing(ROW_GAP)
        .align_y(Center);
    let core = button(container(content).center_y(Fill))
        .width(Fill)
        .height(ROW_HEIGHT)
        .padding(Padding {
            left: ROW_PADDING,
            right: ROW_PADDING,
            ..Padding::ZERO
        })
        .on_press(super::Message::SelectChannel(channel_id))
        .style(move |theme: &Theme, _status| {
            let row = palette::container::list_row(theme, selected, hovered);
            let native = button::Style {
                background: row.background,
                text_color: row_text_color(theme, bright, muted),
                border: row.border,
                ..button::Style::default()
            };
            skin::dressed_button(theme, Part::DmItem, row_states(selected, hovered), native)
        });
    let core = moving(Part::DmItem, row_states(selected, false), core);
    let pill = (model.unread && !selected).then(|| {
        container(
            container(space())
                .width(UNREAD_PILL_WIDTH)
                .height(UNREAD_PILL_HEIGHT)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().text_primary.into()),
                    border: border::rounded(border::right(UNREAD_PILL_WIDTH)),
                    ..container::Style::default()
                }),
        )
        .center_y(ROW_HEIGHT)
    });
    // `.dmItemMuted { opacity: 0.5 }` (#633): the sidebar's colour at half over the whole
    // row is the row at half opacity on the sidebar. It takes no input.
    let veil = muted.then(|| {
        container(space())
            .width(Fill)
            .height(ROW_HEIGHT)
            .style(|theme: &Theme| container::Style {
                background: Some(
                    theme
                        .colors()
                        .background_secondary
                        .scale_alpha(MUTED_OPACITY)
                        .into(),
                ),
                ..container::Style::default()
            })
    });
    let target = Hovered::Dm(channel_id);
    let row = mouse_area(
        stack![container(core).padding(Padding {
            left: ROW_MARGIN,
            right: ROW_MARGIN,
            ..Padding::ZERO
        })]
        .push(pill)
        .push(veil)
        .width(Fill),
    )
    .on_enter(super::Message::Hover(target))
    .on_exit(super::Message::Unhover(target));
    // A right press opens the DM's menu (`DMListItem.tsx:304-324`, Daily use 31).
    super::menus::trigger(row.into(), super::menus::dm::target(channel_id))
}

/// The preview line (`.dmItemSubtext`): the prefix and the text on one line, cut at the
/// row's end; a message's Markdown drawn inline ([`preview_markdown`]); "Sent an attachment"
/// in italics (`.dmItemSubtextItalic`).
fn preview_view<'a>(
    app: Option<&App>,
    channel_id: Snowflake,
    preview: &DmPreviewText,
    names: Option<&EmojiImages<'_>>,
    color: impl Fn(&Theme) -> Color + Copy + 'a,
) -> Element<'a, super::Message> {
    if let Some(app) = app.filter(|_| preview.markdown) {
        return preview_markdown(app, channel_id, preview, names, color);
    }
    if !preview.italic {
        let line = text(format!("{}{}", preview.prefix, preview.text))
            .size(SUBTEXT_SIZE)
            .line_height(Pixels(PREVIEW_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(color(theme)),
            });
        return container(line).width(Fill).clip(true).into();
    }
    let body = iced::widget::span(preview.text.clone()).font(if preview.italic {
        iced::Font {
            style: iced::font::Style::Italic,
            ..crate::theme::fonts::FONT_SANS_MEDIUM
        }
    } else {
        FONT_SANS_MEDIUM
    });
    let spans: Vec<iced::widget::text::Span<'a, (), iced::Font>> =
        vec![iced::widget::span(preview.prefix.clone()), body];
    let line: iced::widget::text::Rich<'a, (), super::Message, Theme> =
        iced::widget::rich_text(spans)
            .size(SUBTEXT_SIZE)
            .line_height(Pixels(PREVIEW_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(color(theme)),
            });
    container(line).width(Fill).clip(true).into()
}

/// A message preview whose text is Markdown: the prefix, then the text of
/// [`preview_content`] drawn inline in the preview's size, weight and colour, its links and
/// spoilers not interactive (`.dmItemPreviewMarkdown a { pointer-events: none }`,
/// `disableInteractions`): a click anywhere opens the DM. Animated emoji do not play
/// (`disableAnimatedEmoji`).
fn preview_markdown<'a>(
    app: &App,
    channel_id: Snowflake,
    preview: &DmPreviewText,
    names: Option<&EmojiImages<'_>>,
    color: impl Fn(&Theme) -> Color + Copy + 'a,
) -> Element<'a, super::Message> {
    use crate::widgets::rich_text;
    let nodes = preview_content(app, &preview.text);
    let resolve_user = |id: Snowflake| display_name(app, id, None);
    let resolve_channel = |id: Snowflake| {
        app.channels.by_id.get(&id).map_or_else(
            || "unknown-channel".to_owned(),
            flaxative_core::channels::name_or_type_label,
        )
    };
    let resolve_role = |_: Snowflake| "unknown-role".to_owned();
    let resolve_role_color = |_: Snowflake| None;
    let revealed = std::collections::BTreeSet::new();
    let ctx = rich_text::RenderCtx {
        resolve_user: &resolve_user,
        resolve_channel: &resolve_channel,
        resolve_role: &resolve_role,
        resolve_role_color: &resolve_role_color,
        revealed_spoilers: &revealed,
        utc_offset: app.utc_offset(),
        now_unix: app.notif_settings.now().unix_millis() / 1000,
        emoji: names.copied(),
        animate_emoji: false,
        // Not message text: the preview's own size, the account's time formats and Visual
        // switches.
        display: rich_text::TextDisplay::markup(app),
    };
    let body = rich_text::rich_text_line(
        &nodes,
        &ctx,
        SUBTEXT_SIZE,
        PREVIEW_LINE_HEIGHT,
        iced::font::Weight::Medium,
    )
    .map(move |_| super::Message::SelectChannel(channel_id));
    let prefix = text(preview.prefix.clone())
        .size(SUBTEXT_SIZE)
        .line_height(Pixels(PREVIEW_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None);
    container(row![prefix, body])
        .width(Fill)
        .height(PREVIEW_LINE_HEIGHT)
        .clip(true)
        .style(move |theme: &Theme| container::Style {
            text_color: Some(color(theme)),
            ..container::Style::default()
        })
        .into()
}

/// `.dmItem { color: --text-primary-muted }`; selected, hovered and unread rows are
/// `--text-primary`.
/// The chip of the other user's worn tag in the one-to-one DM `channel_id` (#1530).
fn dm_chip(app: &App, channel_id: Snowflake, media: &media::State) -> Option<tag_chip::ChipArt> {
    let channel = app.channels.by_id.get(&channel_id)?;
    let [user] = channel.recipients.as_slice() else {
        return None;
    };
    if channel.r#type != ChannelType::Dm {
        return None;
    }
    let chip = flaxative_core::guild_tags::tag_chip(app, user.id, Some(user), None)?;
    let images = super::status_popout::images(media, super::status_popout::endpoints(app));
    Some(tag_chip::art(&chip, ChipSize::Dense, images.as_ref()))
}

/// [`row_color`] of a row that may be `muted`: `.dmItemMuted { color: --text-tertiary-muted }`
/// unless selected, hovered or unread (#633).
#[must_use]
pub fn row_text_color(theme: &Theme, bright: bool, muted: bool) -> Color {
    if muted && !bright {
        theme.colors().text_tertiary_muted
    } else {
        row_color(theme, bright)
    }
}

fn row_color(theme: &Theme, bright: bool) -> Color {
    if bright {
        theme.colors().text_primary
    } else {
        theme.colors().text_primary_muted
    }
}

/// A DM button of the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeaderButtonKind {
    /// "Pinned messages".
    Pins,
    /// "Create group DM", in a DM with a friend.
    CreateGroupDm,
    /// "Add friends to group", in a group with room left.
    AddFriends,
}

/// A button of the header of a DM, a group or personal notes, before the members toggle.
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderButton {
    pub kind: HeaderButtonKind,
    pub icon: IconName,
    pub label: &'static str,
    pub message: Message,
}

/// What the header of the open DM, group or personal notes shows besides the name: the
/// picture (32 px, `CHANNEL_HEADER_DM_AVATAR_SIZE_PX`) and the DM buttons.
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderModel {
    pub channel_id: Snowflake,
    pub avatar: DmAvatar,
    pub status: Option<UserStatus>,
    pub buttons: Vec<HeaderButton>,
}

/// The header of the selected channel when it is a DM, a group DM or personal notes
/// (`ChannelHeader.tsx:539-570`): Pins always; "Create group DM" in a DM with a friend (not
/// a bot); "Add friends to group" while a group has room. `None` for other channels.
#[must_use]
pub fn header_model(app: &App) -> Option<HeaderModel> {
    let channel_id = app.ui.selected_channel?;
    let row = dm_row(app, channel_id)?;
    let channel = app.channels.by_id.get(&channel_id)?;
    let mut buttons = vec![HeaderButton {
        kind: HeaderButtonKind::Pins,
        icon: IconName::PushPin,
        label: PINNED_MESSAGES,
        message: Message::OpenPins(channel_id),
    }];
    match channel.r#type {
        ChannelType::Dm => {
            let friend = channel.recipients.first().filter(|user| {
                !user.bot
                    && flaxative_core::social::relationship(app, user.id)
                        .is_some_and(|relationship| relationship.r#type == RelationshipType::Friend)
            });
            if let Some(user) = friend {
                buttons.push(HeaderButton {
                    kind: HeaderButtonKind::CreateGroupDm,
                    icon: IconName::UserPlus,
                    label: CREATE_GROUP_DM,
                    message: Message::CreateGroupWith(user.id),
                });
            }
        }
        ChannelType::GroupDm => {
            let can_add = matches!(
                flaxative_core::selectors::dm_welcome(app, channel_id),
                Some(flaxative_core::selectors::DmWelcome::Group { can_add: true, .. })
            );
            if can_add {
                buttons.push(HeaderButton {
                    kind: HeaderButtonKind::AddFriends,
                    icon: IconName::UserPlus,
                    label: ADD_FRIENDS_TO_GROUP,
                    message: Message::AddFriends(channel_id),
                });
            }
        }
        _ => {}
    }
    Some(HeaderModel {
        channel_id,
        avatar: row.avatar,
        status: row.status,
        buttons,
    })
}

/// The member list of a group DM (`getGroupDMMemberGroups`): the user and the recipients,
/// "Online" then "Offline" (invisible counts as offline), each by name; the owner wears the
/// crown. Empty groups are left out. Empty for a channel that is not a group DM.
#[must_use]
pub fn member_groups(app: &App, channel_id: Snowflake) -> Vec<MemberGroupModel> {
    let Some(channel) = app
        .channels
        .by_id
        .get(&channel_id)
        .filter(|channel| channel.r#type == ChannelType::GroupDm)
    else {
        return Vec::new();
    };
    let me = app.session.user().map(|user| user.id);
    let ids = me
        .into_iter()
        .chain(channel.recipients.iter().map(|user| user.id));
    let mut online: Vec<MemberModel> = Vec::new();
    let mut offline: Vec<MemberModel> = Vec::new();
    let mut seen: Vec<Snowflake> = Vec::new();
    for user_id in ids {
        if seen.contains(&user_id) {
            continue;
        }
        seen.push(user_id);
        let status = status_of(app, user_id);
        let (custom_status, game) = MemberModel::lines(app, user_id);
        let member = MemberModel {
            user_id,
            name: display_name(app, user_id, None),
            status: status.clone(),
            owner: channel.owner_id == Some(user_id),
            role_color: None,
            bot: app.users.get(user_id).is_some_and(|user| user.bot),
            avatar: media::user_avatar(app, user_id, None),
            custom_status,
            game,
            // Cosmetics are worn in a community: a group DM has none.
            cosmetics: None,
        };
        if matches!(status, UserStatus::Offline | UserStatus::Invisible) {
            offline.push(member);
        } else {
            online.push(member);
        }
    }
    [(ONLINE, online), (OFFLINE, offline)]
        .into_iter()
        .filter(|(_, members)| !members.is_empty())
        .map(|(label, mut members)| {
            members.sort_by_key(|member| member.name.to_lowercase());
            MemberGroupModel {
                label: label.to_owned(),
                count: members.len() as u64,
                members,
                icon: None,
            }
        })
        .collect()
}

/// `modal` centred over `base` on the backdrop; a press on the backdrop publishes `close`.
/// Nothing under the backdrop is hovered or clicked.
pub fn over<'a>(
    base: Element<'a, super::Message>,
    modal: Element<'a, super::Message>,
    close: super::Message,
) -> Element<'a, super::Message> {
    let backdrop = opaque(
        mouse_area(
            container(space().width(Fill).height(Fill))
                .style(crate::widgets::modal::backdrop_style),
        )
        .on_press(close),
    );
    stack![base, backdrop, container(opaque(modal)).center(Fill)].into()
}

/// `.dmItemMuted { opacity: 0.5 }` (`DirectMessageList.module.css:451-454`).
pub const MUTED_OPACITY: f32 = 0.5;

/// The disc and glyph of the "Friends" entry: `.clickableItemIcon { width: 2rem }`,
/// `iconSize5` (1.25 rem), as the personal notes entry.
const FRIENDS_DISC: f32 = 32.0;
const FRIENDS_GLYPH: f32 = 20.0;

/// The DM list's "Friends" entry (`DirectMessageList.tsx:543-572`, the `ClickableItem` of
/// the personal notes entry): the people glyph on its disc, "Friends", and the count of
/// friend requests waiting for an answer in a mention badge (`MentionBadge mentionCount=
/// {pendingCount}`, #633); selected while the friends page shows.
fn friends_entry<'a>(selected: bool, pending: u32) -> Element<'a, super::Message> {
    let disc = container(
        svg(icons::svg(IconName::UsersThree))
            .width(FRIENDS_GLYPH)
            .height(FRIENDS_GLYPH)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(if selected {
                    theme.colors().brand_primary_fill
                } else {
                    theme.colors().text_primary
                }),
            }),
    )
    .center(FRIENDS_DISC)
    .style(move |theme: &Theme| container::Style {
        background: Some(
            if selected {
                theme.colors().brand_primary
            } else {
                theme.colors().guild_list_foreground
            }
            .into(),
        ),
        border: border::rounded(FRIENDS_DISC / 2.0),
        ..container::Style::default()
    });
    let label = text(super::friends::FRIENDS)
        .size(NAME_SIZE)
        .line_height(Pixels(NAME_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .width(Fill);
    let badge = (pending > 0).then(|| crate::widgets::badge::mention(pending));
    let core = button(
        container(
            row![disc, label]
                .push(badge)
                .spacing(ROW_GAP)
                .align_y(Center),
        )
        .center_y(Fill),
    )
    .width(Fill)
    .height(notes::ENTRY_HEIGHT)
    .padding(Padding {
        left: ROW_PADDING,
        right: ROW_PADDING,
        ..Padding::ZERO
    })
    .on_press(super::Message::Friends(super::friends::Message::Open))
    .style(move |theme: &Theme, status| {
        let colors = theme.colors();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if selected {
                Some(colors.background_modifier_selected.into())
            } else if hovered {
                Some(colors.background_modifier_hover.into())
            } else {
                None
            },
            text_color: if selected || hovered {
                colors.text_primary
            } else {
                colors.text_primary_muted
            },
            border: border::rounded(theme.tokens().radii.md),
            ..button::Style::default()
        }
    });
    column![
        space().height(notes::ENTRY_TOP),
        container(core).padding(Padding {
            left: ROW_MARGIN,
            right: ROW_MARGIN,
            ..Padding::ZERO
        }),
    ]
    .into()
}
