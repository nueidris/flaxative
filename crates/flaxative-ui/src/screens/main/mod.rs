//! The main screen: guild rail, channel sidebar, header and member list around the message
//! view.
//!
//! ```text
//! +------+-----------+-----------------------------+---------+
//! | rail | sidebar   | header                      |         |
//! | 72   | 200..=480 +-----------------------------+ members |
//! |      | (drag the | message list                | 264     |
//! |      |  edge)    | composer                    |         |
//! +------+-----------+-----------------------------+---------+
//! ```
//!
//! [`model`] computes what is shown from the store; [`view`] draws it; what the user does
//! comes out as a [`Message`], which [`update`] turns into the `UserAction`s the store
//! understands. The message view in the middle is [`messages`], with its own model, state
//! and messages; who is in the sidebar's voice channels is [`voice_participants`]. At the
//! bottom of the sidebar, [`user_area`] has the mute, deafen and settings buttons, and above
//! them, while in voice, the connection panel ([`voice_panel`]) whose status line opens the
//! connection details ([`voice_details`]). A selected voice channel shows the [`call`] view
//! in place of the message view. In a server voice call, its chat button opens the existing
//! channel messages in the right sidebar beside the call stage; DM calls retain their compact
//! call-over-chat layout. The call's
//! soundboard button opens the [`soundboard`] popout over it, the voice panel's opens it
//! above the panel. A right-click on a voice
//! participant opens the [`participant_menu`] over everything, and one on a stream tile the
//! [`stream_menu`]; resting the cursor on a
//! streaming participant opens its [`stream_hover`] card; the [`screenshare`] source
//! picker is a modal over the screen while the store picks a source, and the text chat's
//! [`modals`] (who reacted, "Edit attachment", refused files, the drop overlay) are over
//! everything but the profile popout, and so are the [`message_actions`]' context menu,
//! forward modal and confirms; the composer's [`expressions`] picker opens above its
//! buttons. A thread opened from the channel shows in the [`threads`] side panel to the
//! right of the channel view (header included; the member list makes way), and its rows are
//! under their channel in the sidebar. The header's [`search`] bar opens its suggestions
//! under it and its results panel in place of the member list; its pin and inbox buttons
//! open the [`pins`] and [`inbox`] popouts under them. A thread selected as the channel is
//! its [full view](threads::full_view): the crumb header, the thread's messages, and its
//! browser, members, menu and settings over the screen. While a stream of the
//! call is watched and another channel is open, its picture-in-picture overlay
//! ([`call::pip`]) floats over the screen; while the window is fullscreen, the call view
//! is all there is. While the store shows a message's picture full size, the
//! [`media_viewer`] (the lightbox) is over everything. The full [`profile_modal`] is over
//! the other modals, under the profile popout and the lightbox. Sizes come from
//! `Tokens::layout` and the web app's CSS modules (each constant names its rule); colours
//! are theme tokens only. A community's [`members_page`] (Server administration 28) takes
//! the channel view's place, header included, while the store shows it in the main area.

pub mod account_state;
pub mod add_account;
pub mod announcements;
pub mod banner_upload;
pub mod call;
pub mod calls;
pub mod camera_preview;
mod cards;
pub mod channel_typing;
pub mod composer;
pub mod cosmetics_picker;
pub mod dms;
pub mod expressions;
pub mod flag_picker;
pub mod forum;
pub mod friends;
mod guild_rail;
pub mod header;
pub mod inbox;
pub mod media;
pub mod media_viewer;
pub mod member_list;
pub mod members_page;
pub mod menus;
pub mod message_actions;
pub mod messages;
pub mod modals;
mod model;
pub mod participant_menu;
pub mod personal_banner;
pub mod pins;
pub mod popout_resize;
pub mod profile_modal;
pub mod profile_popout;
pub mod quick_switcher;
pub mod rail_model;
pub mod screenshare;
pub mod search;
mod sidebar;
pub mod soundboard;
mod spaces;
pub mod status_popout;
pub mod stream_hover;
pub mod stream_menu;
pub mod tag_card;
pub mod threads;
pub mod update_button;
// Settings plan Task 22: the bar while streaming privacy is on.
pub mod streamer_bar;
pub mod user_area;
pub mod voice_details;
pub(crate) mod voice_chat;
pub mod voice_note;
pub mod voice_panel;

pub mod voice_participants;

use flaxative_core::settings::Popout;
use flaxative_core::theme_css::Part;
use flaxative_core::ui::{SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};
use flaxative_core::{App, SettingsTab, UserAction};
use fluxer_proto::Snowflake;
use iced::widget::{column, container, mouse_area, row, space, stack};
use iced::{Fill, Padding, Point, Rectangle};

pub use self::guild_rail::label_id as rail_label_id;
pub use self::guild_rail::{
    COUNT_TAB_HEIGHT, COUNT_TAB_MIN_WIDTH, LeftEdge, count_tab_text, count_tab_width, left_edge,
};
pub(crate) use self::model::channel_name;
pub use self::model::{
    ACRONYM_FALLBACK, ACRONYM_MAX_CHARS, BANNER_DEFAULT_ASPECT, BannerLayout, ChannelItem,
    DM_LIST_TITLE, GroupHeaderModel, GuildRailItem, HeaderModel, HomeItem, MainModel,
    MemberGroupModel, MemberListModel, MemberModel, Members, RowModel, SidebarModel,
    SidebarSectionModel, UserAreaModel, VoiceClicks, acronym, group_dm_color, model, model_with,
};
pub use self::rail_model::{RailGroup, RailModel, account_label, rail_model};
pub use self::sidebar::{
    BannerGeometry, State as SidebarState, banner_collapse_progress, banner_geometry,
    banner_glass_opacity,
};
use self::spaces::Spaces;
use crate::Element;
use crate::app::Local;
use crate::theme::DARK;
use crate::theme::skin::RailSide;
use crate::widgets::covered::alone;
use crate::widgets::popout;
use crate::widgets::resizable_split::resizable_split;
use crate::widgets::{rich_text, text_selection};

/// Permission-aware actions distinct from joining the voice row itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceChannelAction {
    OpenChat,
    Invite,
    Edit,
}

/// Render-time identity of account-scoped Favorites interactions. Same channel and category
/// IDs on another instance or for another signed-in viewer must never receive a stale drop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FavoriteActor {
    instance: String,
    user: Snowflake,
}
impl FavoriteActor {
    #[must_use]
    pub fn of(app: &App) -> Option<Self> {
        Some(Self { instance: app.session.instance.as_str().to_owned(), user: app.session.user()?.id })
    }

    #[must_use]
    pub fn matches(&self, app: &App) -> bool {
        app.session.instance.as_str() == self.instance && app.session.user().is_some_and(|user| user.id == self.user)
    }
}

/// What the user did on the main screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Select the dedicated Favorites workspace without changing the routed channel.
    SelectFavorites,
    /// Desired membership captured from the actual rendered control, scoped to its account.
    SetFavoriteChannel {
        actor: FavoriteActor,
        edit: fluxer_proto::prefs::FavoriteChannelEdit,
    },
    /// A message-view event in the split pane, routed to that tab's independent scroll state.
    SplitMessages {
        tab_id: u64,
        message: messages::Message,
    },
    /// A native split-view control or resize.
    SplitAction(flaxative_core::desktop_tabs::DesktopTabAction),
    /// A guild of the rail was clicked; `None` is the DM button.
    SelectGuild(Option<Snowflake>),
    /// What was done in the rail group of another account than the one shown (multi-instance
    /// plan Task 20): the shell brings that account to the front, then does it there.
    InAccount(flaxative_core::AccountKey, Box<Message>),
    /// The "Add an account" button at the end of a grouped rail (multi-instance spec §6.3).
    AddAccount,
    /// Expand or collapse a folder without switching accounts or writing settings.
    ToggleGuildFolder(flaxative_core::AccountKey, i64),
    /// A press on a rail group's label (#1576): collapse (`true`) or expand account `key`'s
    /// group. Never wrapped in [`Message::InAccount`]: the account stays where it is.
    SetRailCollapsed {
        key: flaxative_core::AccountKey,
        collapsed: bool,
    },
    /// What the shown screen asks of another account without bringing it to the front
    /// (multi-instance plan Task 30): the call panel's disconnect, "Try again" and "Dismiss"
    /// for a call on another account, and the answer to a ring on another account. The shell
    /// sends the message's action to that account; with the shown account's key it is that
    /// account's message.
    ForAccount(flaxative_core::AccountKey, Box<Message>),
    /// A channel (or DM) of the sidebar was clicked: a text channel, or the voice channel
    /// the user is in.
    SelectChannel(Snowflake),
    /// Open a visible account Favorite shortcut through its owning guild.
    SelectFavoriteChannel(Snowflake),
    VoiceChannelAction {
        channel_id: Snowflake,
        action: VoiceChannelAction,
    },
    /// A voice channel the user is not in was clicked.
    JoinVoice {
        guild_id: Option<Snowflake>,
        channel_id: Snowflake,
    },
    /// A voice participant of the sidebar was right-clicked at `position` (in the window):
    /// the one connection, or with `None` the user as a whole (the row of a user who is in
    /// the channel from several devices). Opens the [`participant_menu`].
    OpenParticipantMenu {
        user_id: Snowflake,
        connection_id: Option<String>,
        position: Point,
    },
    /// The "(N)" beside a participant on several devices was clicked: show the devices, or
    /// hide them again.
    ToggleDevices {
        channel_id: Snowflake,
        user_id: Snowflake,
    },
    /// The game tile of `user_id`'s voice row in `channel_id` came near the sidebar's
    /// viewport (`in_view`), or left it: its picture is asked for only while it is near
    /// (`voice_participants::GAME_ANTICIPATE`, `media::game_pictures_wanted`).
    VoiceGameInView {
        channel_id: Snowflake,
        user_id: Snowflake,
        in_view: bool,
    },
    /// A category of the sidebar was clicked: collapse it, or expand it again.
    ToggleCategory(Snowflake),
    /// A Favorite category's name editor or collapse control.
    BeginFavoriteCategoryEdit {
        category_id: Option<String>,
        name: String,
    },
    /// Delete a Favorite category; its channels remain favorited and become ungrouped.
    DeleteFavoriteCategory { actor: FavoriteActor, category_id: String },
    RenameFavoriteCategory { actor: FavoriteActor, category_id: String },
    OpenFavoriteCategoryMenu { actor: FavoriteActor, category_id: String, position: iced::Point },
    /// Reorder an account-synced Favorite category by stable neighbor ID.
    ReorderFavoriteCategory {
        actor: FavoriteActor,
        category_id: String,
        before_category_id: Option<String>,
    },
    /// Reorder or regroup an account-synced Favorite channel by stable neighbor ID.
    ReorderFavoriteChannel { actor: FavoriteActor, edit: fluxer_proto::prefs::FavoriteChannelReorderEdit },
    /// A refused Favorites drop (stale or incompatible source/target pair).
    FavoriteDropIgnored,
    FavoriteCategoryDraftChanged(String),
    SaveFavoriteCategoryDraft,
    CancelFavoriteCategoryDraft,
    SetFavoriteCategoryCollapsed {
        actor: FavoriteActor,
        category_id: String,
        collapsed: bool,
    },
    /// A channel or category was dragged to another place in the sidebar (Server
    /// administration 32).
    MoveChannel(flaxative_core::admin::ChannelMove),
    /// The sidebar row of `user_id` in the voice channel `from` was dropped on the voice
    /// channel `to` (#1555): move them there, as "Move to…" does
    /// ([`participant_menu::drop_actions`]).
    DropParticipant {
        user_id: Snowflake,
        from: Snowflake,
        to: Snowflake,
    },
    /// A link channel of the sidebar was clicked: open its URL, behind the external-link
    /// warning unless its host is trusted.
    OpenExternal(String),
    /// Something happened in the external-link warning.
    ExternalLink(modals::external_link::Message),
    /// Something happened in the invite accept modal or its error modal (Daily use 34a).
    InviteAccept(modals::invite_accept::Message),
    /// The sidebar's edge is being dragged to this width, in logical pixels.
    SidebarResized(u16),
    /// The trailing server voice chat uses the shared resize divider.
    VoiceChatResized(u16),
    /// The channel list was scrolled this far down: the guild banner collapses (#208).
    ChannelListScrolled(f32),
    /// The member list button of the header was clicked.
    ToggleMembers,
    /// The gear of the user area was clicked.
    OpenSettings,
    /// The microphone button of the user area.
    ToggleSelfMute,
    /// The speaker button of the user area.
    ToggleSelfDeaf,
    /// The microphone or the speaker button was right-clicked: Settings → Voice & video.
    OpenVoiceSettings,
    /// Something happened on the voice connection panel or in its details.
    Voice(voice_panel::Message),
    /// Something happened in the call view or on its header button.
    Call(call::Message),
    /// Something happened on the picture-in-picture overlay.
    Pip(call::pip::Message),
    /// The stream details panel (#1166): a click beside it, "Copy".
    StreamDetails(call::stream_details::Message),
    /// Something happened in the soundboard popout.
    Soundboard(soundboard::Message),
    /// Something happened about a DM call: the incoming-call prompt, a DM's call button or
    /// its call row.
    Calls(calls::Message),
    /// Something happened in the message view.
    Messages(messages::Message),
    /// The window-wide part of selecting message text (#946): a press anywhere, the
    /// release, Ctrl+C (the shell copies before it gets here).
    TextSelection(crate::widgets::text_selection::Root),
    /// Something happened in the thread side panel, the create pane or a sidebar thread row.
    Threads(threads::Message),
    /// Something happened in the DM list, a DM's header or welcome, or a DM modal.
    Dms(dms::Message),
    /// Something happened in the lightbox.
    MediaViewer(media_viewer::Message),
    /// Something happened in the expression picker, or a shortcut for it (Text chat 27).
    Expressions(expressions::Message),
    /// Something happened in the open participant menu.
    ParticipantMenu(participant_menu::Message),
    /// Something happened in the open stream menu.
    StreamMenu(stream_menu::Message),
    /// A channel row, a category header, a guild icon, the guild header (Daily use 29), a
    /// member row, a message author, a mention or a DM row (Daily use 31) was right-pressed,
    /// or something happened in the menu that opened.
    Menus(menus::Message),
    /// Something happened in the "Change friend nickname" modal (Daily use 31).
    FriendNickname(modals::friend_nickname::Message),
    /// Something happened in the "Notification settings" modal (Daily use 30).
    NotificationSettings(modals::notification_settings::Message),
    /// Something happened in "Edit community profile" (member cosmetics plan Task 30).
    CommunityProfile(modals::community_profile::Message),
    /// Something happened in a voice refusal modal (Daily use 36).
    VoiceRefusal(modals::voice_refusal::Message),
    /// Something happened in a developer-mode "Debug …" dialog (#1243).
    RecordDebug(modals::record_debug::Message),
    /// Something happened in "Voice connection confirmation" (#1539).
    VoiceConnectionConfirm(modals::voice_connection_confirm::Message),
    /// The user area's avatar and name were clicked, or something happened in the status
    /// popout (Daily use 32).
    StatusPopout(status_popout::Message),
    /// Something happened in the custom status modal (Daily use 32).
    CustomStatus(modals::custom_status::Message),
    /// Something happened in the open screen-share menu.
    ScreenShare(screenshare::Message),
    /// Something happened in the open camera menu (Camera plan, Task 14).
    Camera(call::camera_menu::Message),
    /// Something happened in "Camera preview".
    CameraPreview(camera_preview::Message),
    /// The camera's notice modal was closed (its X, the backdrop, Escape).
    CameraNotice,
    /// A user was clicked (a member list row, a message author, a voice participant):
    /// open their profile popout next to `bounds` (window coordinates), seen from
    /// `guild_id`.
    OpenProfile {
        user_id: Snowflake,
        guild_id: Option<Snowflake>,
        bounds: Rectangle,
    },
    /// The pointer entered (`hovered`) or left a voice participant: resting there fetches
    /// the profile (`useUserProfileHoverPreload`, #218).
    HoverProfile {
        user_id: Snowflake,
        guild_id: Option<Snowflake>,
        hovered: bool,
    },
    /// A tag chip was clicked: its community's tag card beside `bounds` (window coordinates;
    /// community tags, #1530).
    OpenTagCard {
        guild_id: Snowflake,
        bounds: Rectangle,
    },
    /// Something happened on the open tag card.
    TagCard(tag_card::Message),
    /// Something happened in the open profile popout.
    Profile(profile_popout::Message),
    /// Something happened in the full profile modal (Daily use 38).
    ProfileModal(profile_modal::Message),
    /// Something happened on a streaming participant's row or on its hover card.
    StreamHover(stream_hover::Message),
    /// The pointer entered something whose image plays on hover.
    Hover(media::Hovered),
    /// The pointer left it.
    Unhover(media::Hovered),
    /// The member list was scrolled, resized or given other content: where it shows it now
    /// (member cosmetics spec §7: images are asked for near there).
    MemberListScrolled(member_list::MemberViewport),
    /// The member list's Activity section's "Show all (N)" (`true`) or "Show less" (`false`)
    /// was pressed (game icons spec §7.8): the window's list shows every card, or the first
    /// [`member_list::ACTIVITY_CAP`].
    MemberListActivityExpanded(bool),
    /// A game card's "+N more" (`true`) or "Show less" (`false`) was pressed (#1536): the
    /// window's card of that game lists every player, or the first
    /// [`member_list::GROUP_ROW_CAP`]. The key's `Debug` names no game.
    MemberListGameExpanded {
        key: flaxative_core::games::groups::PlayKey,
        expanded: bool,
    },
    /// Something happened in the search bar, its suggestions or the results panel.
    Search(search::Message),
    /// The header's pin button: open the channel's pins, or close them.
    TogglePins,
    /// Something happened in the pins popout.
    Pins(pins::Message),
    /// The header's inbox button.
    ToggleInbox,
    /// Something happened in the inbox popout.
    Inbox(inbox::Message),
    /// A pins or inbox popout edge was dragged (#395).
    PopoutResize(popout_resize::Message),
    /// The header's update button, or a button of an update modal (Text chat 73).
    Update(flaxative_core::update::UpdateAction),
    /// Something happened in the forum view, its popouts or its modal (Text chat 45).
    Forum(forum::Message),
    /// The header's "Follow", the follow modal, or a crossposted copy's community card
    /// (Text chat 48).
    Announcements(announcements::Message),
    /// The friends page (Daily use 33).
    Friends(friends::Message),
    /// The leave confirm of a group or a community (Daily use 33).
    Leave(modals::leave::Message),
    /// The invite modal of a channel (Daily use 34b).
    Invite(modals::invite::Message),
    /// The voice message modal and its error modal (voice messages spec §5.2).
    VoiceNote(voice_note::Message),
    /// The guild rail's add button, its menu and "Create or join a community" (Daily use
    /// 34b).
    AddGuild(modals::add_guild::Message),
    /// A category's "+" and the create-channel and create-category modals (#663).
    ChannelCreate(modals::channel_create::Message),
    /// The duplicate-channel modal (Server administration 29).
    DuplicateChannel(modals::duplicate_channel::Message),
    /// Something in "Add to saved media" (Daily use 37a).
    SavedMedia(modals::add_saved_media::Message),
    /// Something in the report message modal (Daily use 39).
    Report(modals::report::Message),
    /// Something on the video player in fullscreen (Text chat 67).
    Video(crate::widgets::video_player::Message),
    /// Something in the quick switcher (Daily use 35).
    QuickSwitcher(quick_switcher::Message),
    /// Something on a community's members page or in its menus and date range modal
    /// (Server administration 28).
    MembersPage(members_page::Message),
    /// A voice channel was clicked while "Confirm before joining voice channels" is on:
    /// "Join voice channel" asks first (Settings plan Task 20).
    AskJoinVoice {
        guild_id: Option<Snowflake>,
        channel_id: Snowflake,
    },
    /// A button of that question, Escape or its backdrop.
    JoinVoiceConfirm(message_actions::confirm::Message),
    /// The streaming privacy bar's "Turn off" (Settings plan Task 22).
    TurnOffStreamingPrivacy,
    /// The pointer entered or left a channel row of the sidebar: a rest of 220 ms loads the
    /// channel (`useChannelHoverPreload`, #1259). DM rows say it with [`Message::Hover`].
    ChannelRowHover {
        channel_id: Snowflake,
        hovered: bool,
    },
}

impl Message {
    /// The store's word for this message. `None` for [`Message::Messages`] (what the
    /// message view tells the store depends on its view-local state, see [`update`]) and
    /// and for what only changes the view or depends on it: the participant menu (opening
    /// it, and what is done in it, which is about the participant it is open for), the shown devices
    /// and the voice connection details (opening them, copying the
    /// endpoint).
    #[must_use]
    pub fn into_action(self) -> Option<UserAction> {
        Some(match self {
            Self::SelectFavorites | Self::SetFavoriteChannel { .. } => return None,
            // A guild opens on its last, else its first channel (#645).
            Self::SelectGuild(Some(guild)) => UserAction::OpenGuild(guild),
            Self::SelectGuild(None) => UserAction::SelectGuild(None),
            Self::SelectChannel(channel) => UserAction::SelectChannel(channel),
            Self::SelectFavoriteChannel(_) | Self::VoiceChannelAction { .. } => return None,
            Self::TurnOffStreamingPrivacy => streamer_bar::turn_off(),
            Self::ChannelRowHover {
                channel_id,
                hovered,
            } => UserAction::HoverChannelRow {
                channel_id,
                hovered,
            },
            Self::JoinVoice {
                guild_id,
                channel_id,
            } => UserAction::JoinVoice {
                guild_id,
                channel_id,
            },
            Self::OpenExternal(url) => UserAction::OpenExternal { url },
            Self::SidebarResized(width) => UserAction::SidebarResized(width),
            Self::VoiceChatResized(_) => return None,
            Self::ToggleMembers => UserAction::ToggleMemberList,
            // The tab that was open last.
            Self::OpenSettings => UserAction::OpenSettings(None),
            Self::ToggleSelfMute => UserAction::ToggleSelfMute,
            Self::ToggleSelfDeaf => UserAction::ToggleSelfDeaf,
            Self::OpenVoiceSettings => UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
            Self::OpenProfile {
                user_id,
                guild_id,
                bounds,
            } => UserAction::OpenProfile {
                user_id,
                guild_id,
                anchor: flaxative_core::ProfileAnchor {
                    x: bounds.x,
                    y: bounds.y,
                    width: bounds.width,
                    height: bounds.height,
                },
            },
            Self::HoverProfile {
                user_id,
                guild_id,
                hovered,
            } => UserAction::HoverProfile {
                user_id,
                guild_id,
                hovered,
            },
            Self::Profile(message) => return profile_action(message),
            Self::VoiceRefusal(message) => return modals::voice_refusal::update(message).pop(),
            Self::RecordDebug(message) => modals::record_debug::update(message),
            Self::VoiceConnectionConfirm(message) => {
                modals::voice_connection_confirm::update(message)
            }
            Self::CameraNotice => UserAction::DismissVoiceError,
            Self::Voice(message) => return message.into_action(),
            Self::Call(message) => return message.into_action(),
            Self::Pip(message) => return message.into_action(),
            // View state, then the store through `update` (#1166).
            Self::StreamDetails(_) => return None,
            Self::Calls(message) => return message.into_action(),
            Self::Update(action) => UserAction::Update(action),
            // Synced with the guild settings since Daily use 17.
            Self::ToggleCategory(channel_id) => UserAction::ToggleCategory { channel_id },
            Self::SetFavoriteCategoryCollapsed { .. } => return None,
            Self::MoveChannel(mv) => {
                UserAction::Admin(flaxative_core::AdminAction::MoveChannel(mv))
            }
            Self::InviteAccept(message) => UserAction::Invite(message.into()),
            Self::ChannelCreate(message) => UserAction::ChannelCreate(message.into()),
            Self::Messages(_)
            | Self::BeginFavoriteCategoryEdit { .. }
            | Self::DeleteFavoriteCategory { .. }
            | Self::RenameFavoriteCategory { .. }
            | Self::OpenFavoriteCategoryMenu { .. }
            | Self::ReorderFavoriteCategory { .. }
            | Self::ReorderFavoriteChannel { .. }
            | Self::FavoriteDropIgnored
            | Self::FavoriteCategoryDraftChanged(_)
            | Self::SaveFavoriteCategoryDraft
            | Self::CancelFavoriteCategoryDraft
            | Self::TextSelection(_)
            | Self::Expressions(_)
            | Self::Threads(_)
            | Self::Dms(_)
            | Self::ExternalLink(_)
            | Self::MediaViewer(_)
            | Self::Soundboard(_)
            | Self::OpenParticipantMenu { .. }
            | Self::ParticipantMenu(_)
            | Self::StreamMenu(_)
            | Self::Menus(_)
            | Self::FriendNickname(_)
            | Self::NotificationSettings(_)
            | Self::CommunityProfile(_)
            | Self::StatusPopout(_)
            | Self::CustomStatus(_)
            | Self::ScreenShare(_)
            | Self::Camera(_)
            | Self::CameraPreview(_)
            | Self::ToggleDevices { .. }
            | Self::DropParticipant { .. }
            | Self::VoiceGameInView { .. }
            | Self::StreamHover(_)
            | Self::Hover(_)
            | Self::Unhover(_)
            | Self::MemberListScrolled(_)
            | Self::MemberListActivityExpanded(_)
            | Self::MemberListGameExpanded { .. }
            | Self::Search(_)
            | Self::TogglePins
            | Self::Pins(_)
            | Self::ToggleInbox
            | Self::Inbox(_)
            | Self::PopoutResize(_)
            | Self::Forum(_)
            | Self::Announcements(_)
            | Self::OpenTagCard { .. }
            | Self::TagCard(_)
            | Self::Friends(_)
            | Self::Leave(_)
            | Self::Invite(_)
            | Self::VoiceNote(_)
            | Self::AddGuild(_)
            | Self::DuplicateChannel(_)
            | Self::SavedMedia(_)
            | Self::Report(_)
            | Self::ProfileModal(_)
            | Self::QuickSwitcher(_)
            | Self::MembersPage(_)
            | Self::AskJoinVoice { .. }
            | Self::JoinVoiceConfirm(_)
            | Self::Video(_)
            | Self::InAccount(..)
            | Self::ForAccount(..)
            | Self::ChannelListScrolled(_)
            | Self::AddAccount
            | Self::ToggleGuildFolder(..)
            | Self::SetRailCollapsed { .. } => return None,
            Self::SplitMessages { .. } | Self::SplitAction(_) => return None,
        })
    }

    /// Whether [`update`] changes the view as well as telling the store
    /// ([`Message::into_action`]): the soundboard buttons, which open the popout as the
    /// store fetches the sounds. Said to an account not shown ([`Message::InAccount`]), such
    /// a message waits until that account is shown and is done there whole (multi-instance
    /// plan Task 30).
    #[must_use]
    pub fn changes_view_too(&self) -> bool {
        matches!(
            self,
            Self::Voice(voice_panel::Message::OpenSoundboard(_))
                | Self::Call(call::Message::OpenSoundboard)
        )
    }
}

/// A DM row, guild icon, or profile trigger hovered or left: a rest of 220 ms loads the DM
/// (`DMListItem.tsx:490-491`, `useChannelHoverPreload`, #1259), the channel a click on the
/// guild would open (`GuildListItem.tsx`, #1323), or the profile of a member row/activity card.
fn row_hover(app: &App, target: media::Hovered, hovered: bool) -> Vec<UserAction> {
    // Member rows and activity cards are profile triggers: resting on either fetches the
    // same guild-scoped profile through the shared hover preload (#218).
    if let Some(user_id) = profile_hover_user(target) {
        return vec![UserAction::HoverProfile {
            user_id,
            guild_id: app.ui.selected_guild,
            hovered,
        }];
    }
    let channel_id = match target {
        media::Hovered::Dm(channel_id) => channel_id,
        media::Hovered::Guild(guild) => {
            match flaxative_core::keynav::guild_open_channel(app, guild) {
                Some(channel_id) => channel_id,
                None => return Vec::new(),
            }
        }
        _ => return Vec::new(),
    };
    vec![UserAction::HoverChannelRow {
        channel_id,
        hovered,
    }]
}

fn profile_hover_user(target: media::Hovered) -> Option<Snowflake> {
    match target {
        media::Hovered::MemberRow(user_id) | media::Hovered::ActivityCard(user_id) => Some(user_id),
        _ => None,
    }
}

/// When one of `actions` is "Mention" (Daily use 18; Shift+click on a user, Daily use 38),
/// it inserts `@name` into the [composer in use](active_composer): each mention that names
/// no composer is given its channel (the thread side panel's, #621), and that composer
/// expects the store to change its text.
fn mentioned(local: &mut Local, app: &App, actions: &mut [UserAction]) {
    let channel = drop_target(app, local);
    let mut any = false;
    for action in actions.iter_mut() {
        if let UserAction::MentionUser { channel_id, .. } = action {
            if channel_id.is_none() {
                *channel_id = channel;
            }
            any = true;
        }
    }
    if any {
        match active_composer(app, local) {
            Some(ComposerAt::Panel) => local
                .account
                .threads
                .panel
                .chat
                .composer
                .expect_store_change(),
            _ => local.account.messages.composer.expect_store_change(),
        }
    }
}

/// What the profile popout's `message` asks of the store.
fn profile_action(message: profile_popout::Message) -> Option<UserAction> {
    use profile_popout::Message as Popout;
    Some(match message {
        Popout::Close => UserAction::CloseProfile,
        Popout::Message(user_id) => UserAction::MessageUser {
            user_id,
            confirmed: false,
        },
        Popout::EditProfile => UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
        // A bio link is an external link like any other: behind the warning.
        Popout::Link(url) => {
            url::Url::parse(&url).ok()?;
            UserAction::OpenExternal { url }
        }
        Popout::RemoveRole {
            guild_id,
            user_id,
            role_id,
        } => profile_modal::remove_role(guild_id, user_id, role_id),
        // `main::update` takes them: they depend on the store.
        Popout::Spoiler(_)
        | Popout::Nothing
        | Popout::BannerHovered(_)
        | Popout::ViewFullProfile
        | Popout::Voice { .. }
        | Popout::OpenTagCard { .. }
        | Popout::AddRole { .. } => return None,
    })
}

/// The video player's message inside `message`, from wherever the player is drawn: an
/// attachment or embed of the channel's or the thread panel's messages, the lightbox, or the
/// fullscreen layer.
fn video_message(message: Message) -> Result<crate::widgets::video_player::Message, Message> {
    use crate::widgets::message_content::{attachments, embed};
    match message {
        Message::Video(video)
        | Message::MediaViewer(media_viewer::Message::Video(video))
        | Message::Messages(messages::Message::Attachment {
            event: attachments::Message::Video(video),
            ..
        })
        | Message::Messages(messages::Message::Embed {
            event: embed::Message::Video(video),
            ..
        })
        | Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Attachment {
                event: attachments::Message::Video(video),
                ..
            }
            | messages::Message::Embed {
                event: embed::Message::Video(video),
                ..
            },
        ))) => Ok(video),
        other => Err(other),
    }
}

/// The attachment messages of either message view that are the screen's (Daily use 37a): the
/// audio cards' drags and hover, the star (removes the item from saved media or opens "Add to
/// saved media"), and the thread panel's "Delete" (Shift is the screen's).
fn attachment_message(
    local: &mut Local,
    message: Message,
    app: &App,
) -> Result<Vec<UserAction>, Message> {
    let (channel_id, message_id, event) = match message {
        Message::Messages(messages::Message::Attachment {
            message: message_id,
            event,
        }) if attachment_event_is_screens(&event, false) => {
            (app.ui.selected_channel, message_id, event)
        }
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Attachment {
                message: message_id,
                event,
            },
        ))) if attachment_event_is_screens(&event, true) => {
            (app.chat.threads.open_panel, message_id, event)
        }
        other => return Err(other),
    };
    let Some(channel_id) = channel_id else {
        return Ok(Vec::new());
    };
    Ok(attachment_event(
        local,
        app,
        (channel_id, message_id),
        event,
    ))
}

/// What the screen does with `event` of an attachment of `message_id` in `channel_id`.
fn attachment_event(
    local: &mut Local,
    app: &App,
    (channel_id, message_id): (Snowflake, Snowflake),
    event: crate::widgets::message_content::attachments::Message,
) -> Vec<UserAction> {
    use crate::widgets::message_content::attachments;
    match event {
        attachments::Message::Audio(event) => local.media.audio.update(message_id, event),
        attachments::Message::Favorite(attachment_id) => {
            use modals::add_saved_media::{Favorite, favorite};
            match favorite(
                app,
                channel_id,
                message_id,
                flaxative_core::MediaItem::Attachment(attachment_id),
            ) {
                Some(Favorite::Remove(action)) => vec![action],
                Some(Favorite::Open(form)) => {
                    local.account.saved_media = Some(form);
                    Vec::new()
                }
                None => Vec::new(),
            }
        }
        attachments::Message::Delete(attachment_id) => vec![UserAction::DeleteAttachment {
            channel_id,
            message_id,
            attachment_id,
            confirmed: local.account.messages.actions.shift,
        }],
        _ => Vec::new(),
    }
}

/// A right press on a picture, GIF or video (an attachment or an embed of either message
/// view, the media viewer's picture) as the menus' `Open` of its media menu (#1211).
fn media_menu_message(message: Message, app: &App) -> Result<menus::Message, Message> {
    use crate::widgets::message_content::{attachments, embed, reactions};
    use flaxative_core::MediaItem;
    let in_view = |panel: bool, message_id: Snowflake, media: MediaItem| {
        let channel = if panel {
            app.chat.threads.open_panel
        } else {
            app.ui.selected_channel
        };
        channel.map(|channel_id| menus::Target::Media {
            channel_id,
            message_id,
            media,
        })
    };
    let (target, position) = match &message {
        Message::Messages(messages::Message::Reactions {
            message: id, event: reactions::Message::Context(emoji, point),
        }) => (
            app.ui.selected_channel
                .and_then(|ch| menus::Reaction::at(app, ch, *id, *emoji))
                .map(menus::Target::Reaction),
            *point,
        ),
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Reactions {
                message: id, event: reactions::Message::Context(emoji, point),
            },
        ))) => (
            app.chat.threads.open_panel
                .and_then(|ch| menus::Reaction::at(app, ch, *id, *emoji))
                .map(menus::Target::Reaction),
            *point,
        ),
        Message::Messages(messages::Message::Attachment {
            message: message_id,
            event:
                attachments::Message::Menu {
                    attachment_id,
                    position,
                },
        }) => (
            in_view(false, *message_id, MediaItem::Attachment(*attachment_id)),
            *position,
        ),
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Attachment {
                message: message_id,
                event:
                    attachments::Message::Menu {
                        attachment_id,
                        position,
                    },
            },
        ))) => (
            in_view(true, *message_id, MediaItem::Attachment(*attachment_id)),
            *position,
        ),
        Message::Messages(messages::Message::Embed {
            message: message_id,
            event: embed::Message::Menu { index, position },
        }) => (
            u32::try_from(*index)
                .ok()
                .and_then(|index| in_view(false, *message_id, MediaItem::Embed(index))),
            *position,
        ),
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Embed {
                message: message_id,
                event: embed::Message::Menu { index, position },
            },
        ))) => (
            u32::try_from(*index)
                .ok()
                .and_then(|index| in_view(true, *message_id, MediaItem::Embed(index))),
            *position,
        ),
        // "More options" of a text file's preview (#377).
        Message::Messages(messages::Message::Attachment {
            message: message_id,
            event:
                attachments::Message::TextPreviewMenu {
                    attachment_id,
                    position,
                },
        }) => (
            app.ui
                .selected_channel
                .map(|channel_id| menus::Target::TextPreview {
                    channel_id,
                    message_id: *message_id,
                    attachment_id: *attachment_id,
                }),
            *position,
        ),
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Attachment {
                message: message_id,
                event:
                    attachments::Message::TextPreviewMenu {
                        attachment_id,
                        position,
                    },
            },
        ))) => (
            app.chat
                .threads
                .open_panel
                .map(|channel_id| menus::Target::TextPreview {
                    channel_id,
                    message_id: *message_id,
                    attachment_id: *attachment_id,
                }),
            *position,
        ),
        Message::MediaViewer(media_viewer::Message::Menu(position)) => (
            media_viewer::model(app, media_viewer::channel_policy(app)).map(|viewer| {
                menus::Target::Media {
                    channel_id: viewer.channel_id,
                    message_id: viewer.message_id,
                    media: viewer.media,
                }
            }),
            *position,
        ),
        _ => return Err(message),
    };
    match target {
        Some(target) => Ok(menus::Message::Open { target, position }),
        // Nowhere to say it: nothing opens.
        None => Ok(menus::Message::Close),
    }
}

/// The media menu's star (#1211): on an item that is not saved, "Add to saved media" opens
/// (as the hover star does) instead of the store hearing a save without a name.
fn saved_media_from_menu(local: &mut Local, app: &App, actions: &mut Vec<UserAction>) {
    use modals::add_saved_media::{Favorite, favorite};
    actions.retain(|action| {
        let UserAction::FavoriteAttachment {
            channel_id,
            message_id,
            media,
            name,
            ..
        } = action
        else {
            return true;
        };
        if !name.is_empty() {
            return true;
        }
        match favorite(app, *channel_id, *message_id, *media) {
            Some(Favorite::Remove(_)) => true,
            Some(Favorite::Open(form)) => {
                local.account.saved_media = Some(form);
                false
            }
            None => false,
        }
    });
}

/// Whether the screen takes this attachment message: the audio cards' view state, the star,
/// and in the thread panel "Delete".
fn attachment_event_is_screens(
    event: &crate::widgets::message_content::attachments::Message,
    panel: bool,
) -> bool {
    use crate::widgets::message_content::{attachments, audio};
    match event {
        attachments::Message::Audio(event) => audio::is_local(event),
        attachments::Message::Favorite(_) => true,
        attachments::Message::Delete(_) => panel,
        _ => false,
    }
}

/// Tells the store about the GIFVs of the channel's list: `visible` when the list reported
/// the rows it shows, else the last report with the hovered row now.
fn gifv_views(local: &mut Local, app: &App, visible: Option<Vec<Snowflake>>) -> Vec<UserAction> {
    let hovered = match local.media.hovered {
        Some(media::Hovered::Message(id)) => Some(id),
        _ => None,
    };
    let visible = visible.unwrap_or_else(|| local.media.videos.visible().to_vec());
    local.media.videos.gifv_views(app, &visible, hovered)
}

/// What the store is told when a hover bar of the channel's list shows or changes with Shift
/// ([`message_actions::bar_bookmark`]).
fn bar_bookmark(local: &Local, app: &App) -> Option<UserAction> {
    let view = &local.account.messages;
    let message_id = match local.media.hovered {
        Some(media::Hovered::Message(id)) => id,
        _ => view.actions.bar_hovered?,
    };
    message_actions::bar_bookmark(&view.actions, app, view.channel()?, message_id)
}

/// The thread shown in the side panel, if any.
fn panel_thread(app: &App) -> Option<Snowflake> {
    threads::panel::model(app).map(|panel| panel.thread_id)
}

/// A composer's expression button toggles the picker's tab on `channel`.
fn open_expressions(
    local: &mut Local,
    app: &App,
    channel: Option<Snowflake>,
    button: composer::InputButton,
    anchor: Rectangle,
) -> Vec<UserAction> {
    if let (Some(tab), Some(channel)) = (expressions::Tab::from_button(button), channel) {
        local
            .expressions
            .toggle_from_composer(channel, tab, anchor, app);
    }
    expression_buttons(local);
    // The GIFs tab starts on its default view (Text chat 28).
    local.expressions.take_gifs_shown().into_iter().collect()
}

/// Whether a game activity's time that counts is on screen, so that the shell draws the
/// window again once a second (`UiMessage::ActivityTick`): the own line or a profile card
/// with a start (`user_area::counter_shown`), or an Activity card's clock
/// (`member_list::clock_shown`, #1413). False otherwise: then no timer runs at all.
#[must_use]
pub fn ticks_every_second(app: &App) -> bool {
    user_area::counter_shown(app) || member_list::clock_shown(app)
}

/// The open tab's button is drawn selected in the composer the picker is open for, and in
/// no other.
pub fn expression_buttons(local: &mut Local) {
    let button = local.expressions.selected_button();
    let open = local.expressions.open.map(|open| open.channel_id);
    for view in [
        &mut local.account.messages,
        &mut local.account.threads.panel.chat,
    ] {
        view.composer.expression_button =
            button.filter(|_| open.is_some() && open == view.channel());
    }
}

/// The composer in use: the side panel's while it is open and was the last one the user
/// worked in (or was just opened), else the channel's. Files dropped on the window and the
/// expression picker's shortcuts go there.
#[must_use]
pub fn active_composer(app: &App, local: &Local) -> Option<ComposerAt> {
    if panel_thread(app).is_some() && local.account.threads.panel.composer_active {
        Some(ComposerAt::Panel)
    } else {
        local
            .account
            .messages
            .channel()
            .map(|_| ComposerAt::Channel)
    }
}

/// The [composer in use](active_composer) when it takes text: not while a bar stands in
/// its place or it is disabled ([`composer::barrier::takes_text`], Daily use 37b). Tab, the
/// quick switcher closing and a key typed while no text box has the focus go to it (Daily
/// use 35). None while a modal layer is over the screen ([`open_modals`]): a key typed in
/// "Verify it's you" never starts a message (Server administration 33).
#[must_use]
pub fn typing_target(app: &App, local: &Local) -> Option<ComposerAt> {
    if !open_modals(local, app).is_empty() {
        return None;
    }
    let at = active_composer(app, local)?;
    let channel = drop_target(app, local)?;
    composer::barrier::takes_text(app, channel).then_some(at)
}

/// One of the screen's two composers: the selected channel's, or the thread side panel's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposerAt {
    Channel,
    Panel,
}

impl ComposerAt {
    /// The widget id of this composer's text box.
    #[must_use]
    pub const fn editor_id(self) -> &'static str {
        match self {
            Self::Channel => crate::widgets::composer::EDITOR_ID,
            Self::Panel => threads::panel::EDITOR_ID,
        }
    }

    /// `message` for this composer, as the window wraps it.
    #[must_use]
    pub fn message(self, message: composer::Message) -> Message {
        let message = messages::Message::Composer(message);
        match self {
            Self::Channel => Message::Messages(message),
            Self::Panel => Message::Threads(threads::Message::Panel(
                threads::panel::Message::Chat(message),
            )),
        }
    }
}

/// The open "Edit attachment" form of a tray, and the composer it belongs to: the
/// channel's, or the thread panel's (#621).
#[must_use]
pub fn attachment_form(local: &Local) -> Option<(ComposerAt, &modals::attachment_edit::Form)> {
    local
        .account
        .messages
        .composer
        .edit_form()
        .map(|form| (ComposerAt::Channel, form))
        .or_else(|| {
            local
                .account
                .threads
                .panel
                .chat
                .composer
                .edit_form()
                .map(|form| (ComposerAt::Panel, form))
        })
}

/// The composer whose Ctrl+V asks the shell for the clipboard, once; the shell hands what
/// the clipboard holds back to it ([`ComposerAt::message`]).
pub fn take_paste_request(local: &mut Local) -> Option<ComposerAt> {
    let channel = local.account.messages.composer.take_paste_request();
    let panel = local
        .account
        .threads
        .panel
        .chat
        .composer
        .take_paste_request();
    match (channel, panel) {
        (_, Some(_)) => Some(ComposerAt::Panel),
        (Some(_), None) => Some(ComposerAt::Channel),
        (None, None) => None,
    }
}

/// The composer files were just pasted, dropped or picked into, once: the shell gives its
/// text box the keyboard, so Enter sends them (#661). The thread panel's first, should
/// both have had files.
pub fn take_attachment_focus(local: &mut Local) -> Option<ComposerAt> {
    let channel = local.account.messages.composer.take_focus();
    let panel = local.account.threads.panel.chat.composer.take_focus();
    if panel {
        Some(ComposerAt::Panel)
    } else {
        channel.then_some(ComposerAt::Channel)
    }
}

/// The channel files dropped on the window go to: the [composer in use](active_composer)'s.
#[must_use]
pub fn drop_target(app: &App, local: &Local) -> Option<Snowflake> {
    match active_composer(app, local)? {
        ComposerAt::Panel => panel_thread(app),
        ComposerAt::Channel => local.account.messages.channel(),
    }
}

/// Applies `message` to the view-local state and says what the store has to be told.
/// Whether some message text is selected (or being selected): the window then reports
/// presses, releases and Ctrl+C ([`text_selection::root`]).
#[must_use]
pub fn text_selection_active(local: &Local) -> bool {
    local.account.messages.text_selection().is_some()
        || local.account.threads.panel.chat.text_selection().is_some()
}

/// Drops the text selection of both lists; whether there was one.
pub fn clear_text_selection(local: &mut Local) -> bool {
    let channel = local.account.messages.clear_text_selection();
    let panel = local.account.threads.panel.chat.clear_text_selection();
    channel || panel
}

/// The selected message text, in either list (Ctrl+C).
#[must_use]
pub fn selected_text(local: &Local, app: &App) -> Option<text_selection::SelectedText> {
    selected_text_in(local, app, None)
}

/// [`selected_text`], only when it is in `message` (when given).
fn selected_text_in(
    local: &Local,
    app: &App,
    message: Option<Snowflake>,
) -> Option<text_selection::SelectedText> {
    [&local.account.messages, &local.account.threads.panel.chat]
        .into_iter()
        .find_map(|state| {
            let selection = state.text_selection()?;
            if message.is_some_and(|message| message != selection.message) {
                return None;
            }
            messages::selected_text(state, app, state.channel()?)
        })
}

pub fn update(local: &mut Local, message: Message, app: &App) -> Vec<UserAction> {
    // One selection in the window: a new one in either list replaces the other's.
    match &message {
        Message::Messages(messages::Message::RichText {
            event: rich_text::Message::Select(text_selection::Event::Press { .. }),
            ..
        }) => {
            local.account.threads.panel.chat.clear_text_selection();
        }
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::RichText {
                event: rich_text::Message::Select(text_selection::Event::Press { .. }),
                ..
            },
        ))) => {
            local.account.messages.clear_text_selection();
        }
        _ => {}
    }
    // The composer worked in is the one in use (`active_composer`).
    match &message {
        Message::Messages(messages::Message::Composer(_))
        | Message::Forum(forum::Message::Composer(_)) => {
            local.account.threads.panel.composer_active = false;
        }
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Composer(_),
        ))) => local.account.threads.panel.composer_active = true,
        _ => {}
    }
    // The moderation modals' fields of a modal the store has closed go (Server
    // administration 27).
    local.account.menus.moderation.sync(app);
    local.account.members_page.sync(app);
    // "Confirm before starting calls" (Settings plan Task 19): its answer closes it; a call
    // started from anywhere else waits for it.
    let answered = matches!(
        message,
        Message::Calls(calls::Message::ConfirmStart(_) | calls::Message::CancelStart)
    );
    if answered {
        local.account.call_confirm = None;
    }
    // An invite card's "Copy community ID" or "Copy channel ID" (#632) toasts as
    // `TextCopyCommands.copy` does.
    let copies_id = matches!(
        &message,
        Message::Messages(messages::Message::Actions(
            message_actions::Message::CopyId(..)
        )) | Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Actions(message_actions::Message::CopyId(..)),
        )))
    );
    let mut actions = route(local, message, app);
    if copies_id && !actions.is_empty() {
        local
            .account
            .menus
            .show_toast(menus::guild::COPIED_TO_CLIPBOARD);
    }
    if !answered {
        calls::hold_back_calls(
            &mut local.account.call_confirm,
            &mut actions,
            app,
            local.account.messages.actions.shift,
        );
    }
    // A join really emitted after any confirmation transitions out of a disconnected
    // preview. The matching channel keeps its open chat; a different join closes it.
    if let Some(channel_id) = actions.iter().find_map(|action| match action {
        UserAction::JoinVoice { channel_id, .. } => Some(*channel_id),
        _ => None,
    }) {
        if local.account.voice_chat_preview == Some(channel_id) {
            local.account.voice_chat_preview = None;
        } else {
            close_voice_chat_preview(local);
        }
    }
    // Whatever closes the full profile saves its note first (Daily use 38).
    local
        .account
        .profile_modal
        .save_before_closing(&mut actions);
    // Shift alone on a user (an author, a mention, a member, a participant) mentions them
    // instead of opening their popout (`PreloadableUserPopout.tsx:83-90`, Daily use 38).
    if local.account.profile_modal.shift_only {
        let mut mentions = false;
        for action in &mut actions {
            if let UserAction::OpenProfile {
                user_id,
                guild_id,
                anchor,
            } = action
            {
                *action = flaxative_core::profiles::user_click(*user_id, *guild_id, *anchor, true);
                mentions = true;
            }
        }
        if mentions {
            mentioned(local, app, &mut actions);
        }
    }
    // The lightbox opens over the message the pointer was on: nothing under it stays
    // hovered, so its hover bar does not wait over the picture for a pointer exit (#610).
    if app.chat.media.lightbox.is_none()
        && actions
            .iter()
            .any(|action| matches!(action, UserAction::OpenMedia { .. }))
    {
        local.media.unhover_all();
        for view in [
            &mut local.account.messages,
            &mut local.account.threads.panel.chat,
        ] {
            view.actions.bar_hovered = None;
            view.actions.quick_reaction_hovered = None;
        }
        actions.extend(gifv_views(local, app, None));
    }
    // A message's "Copy text", "Copy message link" and "Copy message ID", from the hover bar,
    // the menu or the thread panel, toast "Copied to clipboard" (`MessageActionUtils.tsx`:
    // `TextCopyCommands.copy`; `MessageContextMenu.tsx:656`; #597).
    if actions
        .iter()
        .any(|action| matches!(action, UserAction::CopyMessage(..)))
    {
        local
            .account
            .menus
            .show_toast(menus::guild::COPIED_TO_CLIPBOARD);
    }
    actions
}

/// Opens the emoji picker to react to `message_id` in `channel_id`, beside `anchor` (the
/// clicked button, in window coordinates).
fn open_reaction_picker(
    local: &mut Local,
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    anchor: Rectangle,
) -> Vec<UserAction> {
    let open = expressions::Message::Open {
        target: flaxative_core::chat::PickTarget::Reaction {
            channel_id,
            message_id,
        },
        anchor: Some(anchor),
    };
    let actions = expressions::update(&mut local.expressions, open, app);
    expression_buttons(local);
    actions
}

fn open_poll_emoji_picker(
    local: &mut Local,
    app: &App,
    channel_id: Snowflake,
    answer: Option<usize>,
) -> Vec<UserAction> {
    let target = match answer {
        Some(answer) => flaxative_core::chat::PickTarget::PollAnswer {
            channel_id,
            answer,
        },
        None => flaxative_core::chat::PickTarget::PollQuestion { channel_id },
    };
    let actions = expressions::update(
        &mut local.expressions,
        expressions::Message::Open {
            target,
            anchor: None,
        },
        app,
    );
    expression_buttons(local);
    actions
}

fn route(local: &mut Local, message: Message, app: &App) -> Vec<UserAction> {
    let message = match video_message(message) {
        Ok(video) => return local.media.videos.update(video, app),
        Err(message) => message,
    };
    let message = match attachment_message(local, message, app) {
        Ok(actions) => return actions,
        Err(message) => message,
    };
    let message = match media_menu_message(message, app) {
        Ok(open) => return route(local, Message::Menus(open), app),
        Err(message) => message,
    };
    match message {
        Message::SelectFavorites => {
            if !rail_model::show_favorites(app) {
                return Vec::new();
            }
            if std::mem::replace(&mut local.account.favorites_open, true) {
                return Vec::new();
            }
            let (ungrouped, categories) = model::favorite_sidebar(app);
            let first = ungrouped.first().or_else(|| {
                categories
                    .iter()
                    .filter(|category| !category.collapsed)
                    .find_map(|category| category.channels.first())
            });
            let actions = first.map_or_else(Vec::new, |channel| favorite_navigation(app, channel.id));
            if !actions.is_empty() {
                close_voice_chat_preview(local);
            }
            actions
        }
        Message::SelectGuild(guild) => {
            if guild.is_some() {
                local.account.friends.opened_over = None;
            }
            local.account.favorites_open = false;
            local.account.favorite_category_draft = None;
            local.account.menus.open = None;
            close_voice_chat_preview(local);
            Message::SelectGuild(guild)
                .into_action()
                .into_iter()
                .collect()
        }
        Message::SetFavoriteChannel { actor, edit } => {
            if !actor.matches(app) || !flaxative_core::settings::favorite_channel_change(app, &edit) {
                return Vec::new();
            }
            local.account.menus.open = None;
            vec![UserAction::Settings(flaxative_core::settings::SettingsAction::EditFavoriteChannel(edit))]
        }
        Message::SetFavoriteCategoryCollapsed { actor, category_id, collapsed } => {
            if !local.account.favorites_open || !actor.matches(app) {
                return Vec::new();
            }
            let Some(prefs) = app.user_settings.queue.prefs() else { return Vec::new(); };
            let favorites = &prefs.favorites;
            if !favorites.categories.iter().any(|category| category.id == category_id)
                || favorites.collapsed_category_ids.contains(&category_id) == collapsed
            {
                return Vec::new();
            }
            vec![UserAction::Settings(flaxative_core::settings::SettingsAction::SetFavoriteCategoryCollapsed(
                fluxer_proto::prefs::FavoriteCategoryCollapse { category_id, collapsed }
            ))]
        }
        Message::SelectFavoriteChannel(channel) => {
            if !rail_model::show_favorites(app) {
                return Vec::new();
            }
            let actions = favorite_navigation(app, channel);
            if !actions.is_empty() {
                close_voice_chat_preview(local);
            }
            actions
        }
        Message::VoiceChannelAction { channel_id, action } => {
            voice_channel_action(local, app, channel_id, action)
        }
        Message::SelectChannel(channel) => {
            // Friends can cover the already selected DM. Reselecting that row
            // won't change the store's channel, so dismiss the cover here.
            if local.account.friends.opened_over == Some(channel) {
                local.account.friends.opened_over = None;
            }
            // An ordinary rail DM/channel is not a Favorites shortcut.
            if local.account.favorites_open && favorite_navigation(app, channel).is_empty() {
                local.account.favorites_open = false;
                local.account.favorite_category_draft = None;
            }
            close_voice_chat_preview(local);
            vec![UserAction::SelectChannel(channel)]
        }
        Message::VoiceChatResized(width) => {
            if local.call.server_voice_chat_open
                && voice_chat::uses_server_chat(app, local.account.voice_chat_preview)
            {
                local.call.voice_chat_width = Some(voice_chat::clamp_width(width));
            }
            Vec::new()
        }
        Message::OpenFavoriteCategoryMenu { actor, category_id, position } => {
            if local.account.favorites_open && actor.matches(app)
                && app.user_settings.queue.prefs().is_some_and(|prefs| prefs.favorites.categories.iter().any(|category| category.id == category_id))
            {
                local.account.menus.favorite_category = Some((actor, category_id));
                route(local, Message::Menus(menus::Message::Open { target: menus::Target::FavoriteCategory, position }), app)
            } else { Vec::new() }
        }
        Message::DeleteFavoriteCategory { actor, category_id } => {
            local.account.menus.open = None;
            local.account.menus.favorite_category = None;
            if local.account.favorites_open && actor.matches(app)
                && app.user_settings.queue.prefs().is_some_and(|prefs| prefs.favorites.categories.iter().any(|category| category.id == category_id))
            {
                if local.account.favorite_category_draft.as_ref().is_some_and(|draft| draft.category_id.as_ref() == Some(&category_id)) {
                    local.account.favorite_category_draft = None;
                }
                vec![delete_favorite_category_action(category_id)]
            } else { Vec::new() }
        }
        Message::RenameFavoriteCategory { actor, category_id } => {
            local.account.menus.open = None;
            local.account.menus.favorite_category = None;
            if local.account.favorites_open && actor.matches(app)
                && let Some(category) = app.user_settings.queue.prefs().and_then(|prefs| prefs.favorites.categories.iter().find(|category| category.id == category_id))
            {
                route(local, Message::BeginFavoriteCategoryEdit { category_id: Some(category_id), name: category.name.clone() }, app)
            } else { Vec::new() }
        }
        Message::ReorderFavoriteCategory { actor, category_id, before_category_id } => {
            if !local.account.favorites_open || !actor.matches(app) { return Vec::new(); }
            app.user_settings.queue.prefs()
                .and_then(|prefs| favorite_category_reorder_action(&prefs.favorites, category_id, before_category_id))
                .into_iter().collect()
        }
        Message::ReorderFavoriteChannel { actor, edit } => {
            if !local.account.favorites_open || !actor.matches(app)
                || flaxative_core::settings::favorite_channel(app, &edit.channel_id, &edit.guild_id).is_none()
            { return Vec::new(); }
            app.user_settings.queue.prefs()
                .and_then(|prefs| {
                    if let Some(before) = &edit.before_channel_id {
                        let anchor = prefs.favorites.channels.iter().find(|channel| &channel.channel_id == before)?;
                        flaxative_core::settings::favorite_channel(app, &anchor.channel_id, &anchor.guild_id)?;
                    }
                    favorite_channel_reorder_action(&prefs.favorites, edit)
                }).into_iter().collect()
        }
        Message::FavoriteDropIgnored => Vec::new(),
        Message::BeginFavoriteCategoryEdit { category_id, name } => {
            local.account.menus.open = None;
            if app.user_settings.queue.prefs().is_some_and(|prefs| {
                category_id.as_ref().is_none_or(|id| {
                    prefs
                        .favorites
                        .categories
                        .iter()
                        .any(|category| &category.id == id)
                })
            }) {
                local.account.favorite_category_draft =
                    Some(crate::account_ui::FavoriteCategoryDraft {
                        category_id,
                        value: name,
                    });
            }
            Vec::new()
        }
        Message::FavoriteCategoryDraftChanged(value) => {
            if let Some(draft) = &mut local.account.favorite_category_draft {
                draft.value = value.chars().take(100).collect();
            }
            Vec::new()
        }
        Message::CancelFavoriteCategoryDraft => {
            local.account.favorite_category_draft = None;
            Vec::new()
        }
        Message::SaveFavoriteCategoryDraft => {
            let Some(draft) = local.account.favorite_category_draft.take() else {
                return Vec::new();
            };
            let Some(prefs) = app.user_settings.queue.prefs() else {
                local.account.favorite_category_draft = Some(draft);
                return Vec::new();
            };
            let name = draft.value.trim();
            if name.is_empty() || name.chars().count() > 100 {
                local.account.favorite_category_draft = Some(draft);
                return Vec::new();
            }
            let edit = if let Some(category_id) = draft.category_id {
                if !prefs
                    .favorites
                    .categories
                    .iter()
                    .any(|category| category.id == category_id)
                {
                    return Vec::new();
                }
                fluxer_proto::prefs::FavoriteCategoryEdit::Rename {
                    category_id,
                    name: name.to_owned(),
                }
            } else {
                // Canonical Fluxer uses favorite-category-<Date.now()>; advance on a collision.
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis();
                let category_id = (stamp..)
                    .map(|value| format!("favorite-category-{value}"))
                    .find(|id| {
                        !prefs
                            .favorites
                            .categories
                            .iter()
                            .any(|category| &category.id == id)
                    })
                    .expect("unused category identifier");
                fluxer_proto::prefs::FavoriteCategoryEdit::Upsert {
                    category_id,
                    name: Some(name.to_owned()),
                    position: None,
                }
            };
            vec![UserAction::Settings(
                flaxative_core::settings::SettingsAction::EditFavoriteCategory(edit),
            )]
        }
        Message::ToggleGuildFolder(key, id) => {
            let folders = &mut local.media.expanded_folders;
            if !folders.remove(&(key, id)) {
                folders.insert((key, id));
            }
            Vec::new()
        }
        Message::Messages(messages::Message::Composer(composer::Message::PollModal(
            modals::poll_create::Message::PickQuestionEmoji,
        ))) => match local
            .account
            .messages
            .composer
            .poll_form()
            .map(|(channel_id, _)| channel_id)
        {
            Some(channel_id) => open_poll_emoji_picker(local, app, channel_id, None),
            None => Vec::new(),
        },
        Message::Messages(messages::Message::Composer(composer::Message::PollModal(
            modals::poll_create::Message::PickAnswerEmoji(answer),
        ))) => match local
            .account
            .messages
            .composer
            .poll_form()
            .map(|(channel_id, _)| channel_id)
        {
            Some(channel_id) => open_poll_emoji_picker(local, app, channel_id, Some(answer)),
            None => Vec::new(),
        },
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Composer(composer::Message::PollModal(
                modals::poll_create::Message::PickQuestionEmoji,
            )),
        ))) => match local
            .account
            .threads
            .panel
            .chat
            .composer
            .poll_form()
            .map(|(channel_id, _)| channel_id)
        {
            Some(channel_id) => open_poll_emoji_picker(local, app, channel_id, None),
            None => Vec::new(),
        },
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Composer(composer::Message::PollModal(
                modals::poll_create::Message::PickAnswerEmoji(answer),
            )),
        ))) => match local
            .account
            .threads
            .panel
            .chat
            .composer
            .poll_form()
            .map(|(channel_id, _)| channel_id)
        {
            Some(channel_id) => open_poll_emoji_picker(local, app, channel_id, Some(answer)),
            None => Vec::new(),
        },
        // "Join this voice channel?" (Settings plan Task 20, `usePendingVoiceConnection.tsx:
        // 88-105`): the question waits in the view; its primary button joins.
        Message::AskJoinVoice {
            guild_id,
            channel_id,
        } => {
            local.account.voice_join_confirm = Some((guild_id, channel_id));
            Vec::new()
        }
        Message::JoinVoiceConfirm(message) => {
            match (message, local.account.voice_join_confirm.take()) {
                (message_actions::confirm::Message::Confirm, Some((guild_id, channel_id))) => {
                    vec![UserAction::JoinVoice {
                        guild_id,
                        channel_id,
                    }]
                }
                _ => Vec::new(),
            }
        }
        Message::Messages(messages::Message::Hovered { message, entered }) => {
            let target = media::Hovered::Message(message);
            if entered {
                local.media.hover(target);
            } else {
                local.media.unhover(target);
            }
            let mut actions = gifv_views(local, app, None);
            if entered {
                actions.extend(bar_bookmark(local, app));
            }
            actions
        }
        // A reaction pill's animated emoji plays while it is hovered (or its tooltip open),
        // in the channel's view or the thread panel's.
        Message::Messages(messages::Message::Reactions {
            message,
            event: crate::widgets::message_content::reactions::Message::Hover { emoji, hovering },
        })
        | Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Reactions {
                message,
                event:
                    crate::widgets::message_content::reactions::Message::Hover { emoji, hovering },
            },
        ))) => {
            if let Some(id) = emoji.id {
                if hovering {
                    local.media.hover_reaction(message, id);
                } else {
                    local.media.unhover_reaction(message, id);
                }
            }
            Vec::new()
        }
        // The add-reaction button at the end of a reaction row opens the emoji picker on its
        // message, beside the button (`MessageReactions.tsx`, `handleOpenReactionPicker`;
        // #1514), in the channel's view or the thread panel's.
        Message::Messages(messages::Message::Reactions {
            message,
            event: crate::widgets::message_content::reactions::Message::AddReaction(anchor),
        }) => match app.ui.selected_channel {
            Some(channel_id) => open_reaction_picker(local, app, channel_id, message, anchor),
            None => Vec::new(),
        },
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Reactions {
                message,
                event: crate::widgets::message_content::reactions::Message::AddReaction(anchor),
            },
        ))) => match app.chat.threads.open_panel {
            Some(thread) => open_reaction_picker(local, app, thread, message, anchor),
            None => Vec::new(),
        },
        // The GIFVs of the rows in view play (Text chat 67).
        Message::Messages(messages::Message::VisibleRows(ids)) => gifv_views(local, app, Some(ids)),
        // The thread side panel's GIFVs play too (#475).
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::VisibleRows(ids),
        ))) => {
            let hovered = match local.media.hovered {
                Some(media::Hovered::Message(id)) => Some(id),
                _ => None,
            };
            local.media.videos.panel_gifv_views(app, &ids, hovered)
        }
        // The composer's GIFs / Media / Stickers / Emojis buttons toggle the picker's tab,
        // on the channel of the composer they are in: the selected channel's, or the thread
        // side panel's (#621).
        Message::Messages(messages::Message::Composer(composer::Message::OpenExpressions {
            button,
            anchor,
        })) => open_expressions(local, app, local.account.messages.channel(), button, anchor),
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Composer(composer::Message::OpenExpressions { button, anchor }),
        ))) => open_expressions(local, app, panel_thread(app), button, anchor),
        // Ctrl+E / Ctrl+G / Ctrl+S toggle the picker on the composer in use, unless "Disable
        // built-ins" is on.
        Message::Expressions(expressions::Message::Shortcut(_))
            if app.machine.shell.keybinds.builtins_disabled =>
        {
            Vec::new()
        }
        Message::Expressions(expressions::Message::Shortcut(tab))
            if active_composer(app, local) == Some(ComposerAt::Panel) =>
        {
            if let Some(thread) = panel_thread(app) {
                let anchor = local.expressions.open.and_then(|open| open.anchor);
                local.expressions.toggle(thread, tab, anchor);
            }
            expression_buttons(local);
            local.expressions.take_gifs_shown().into_iter().collect()
        }
        Message::Expressions(message) => {
            // Shift also expands the hover bar and skips the message confirms; in a forum it
            // opens a post in full view and makes Enter in the search start a post.
            let mut bookmark = None;
            if let expressions::Message::Modifiers(modifiers) = &message {
                local.account.messages.actions.shift = modifiers.shift();
                local.account.forum.shift = modifiers.shift();
                local.account.profile_modal.shift_only = modifiers.shift()
                    && !(modifiers.control() || modifiers.alt() || modifiers.logo());
                bookmark = bar_bookmark(local, app);
            }
            let mut actions = expressions::update(&mut local.expressions, message, app);
            actions.extend(bookmark);
            // The custom status modal's emoji, picked in the pick-one mode (Daily use 32).
            if let Some(emoji) = local.expressions.take_picked() {
                modals::custom_status::pick(&mut local.account.status.custom_status, emoji);
            }
            // An emoji picked into a composer changes its text in the store.
            for action in &actions {
                if let UserAction::PickEmoji {
                    target: flaxative_core::chat::PickTarget::Composer { channel_id },
                    ..
                } = action
                {
                    for view in [
                        &mut local.account.messages,
                        &mut local.account.threads.panel.chat,
                    ] {
                        if view.channel() == Some(*channel_id) {
                            view.composer.expect_store_change();
                        }
                    }
                }
                if let UserAction::PickEmoji {
                    target,
                    emoji,
                    ..
                } = action
                {
                    let (channel_id, answer) = match target {
                        flaxative_core::chat::PickTarget::PollAnswer {
                            channel_id,
                            answer,
                        } => (*channel_id, Some(*answer)),
                        flaxative_core::chat::PickTarget::PollQuestion { channel_id } => {
                            (*channel_id, None)
                        }
                        _ => continue,
                    };
                    local.account.messages.composer.pick_poll_emoji(
                        channel_id,
                        answer,
                        emoji,
                        app,
                    );
                    local.account.threads.panel.chat.composer.pick_poll_emoji(
                        channel_id,
                        answer,
                        emoji,
                        app,
                    );
                }
            }
            expression_buttons(local);
            actions
        }
        Message::OpenTagCard { guild_id, bounds }
        | Message::Messages(messages::Message::OpenTagCard { guild_id, bounds })
        | Message::Friends(friends::Message::OpenTagCard { guild_id, bounds })
        | Message::Profile(profile_popout::Message::OpenTagCard { guild_id, bounds })
        | Message::ProfileModal(profile_modal::Message::OpenTagCard { guild_id, bounds })
        | Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::OpenTagCard { guild_id, bounds },
        ))) => tag_card::open(&mut local.account.tag_card, guild_id, bounds),
        Message::TagCard(message) => tag_card::update(&mut local.account.tag_card, message),
        // The full profile's "More" (#629): its menu under the button, right edges aligned
        // (`openFromElementBottomRight`).
        Message::ProfileModal(profile_modal::Message::More { user_id, bounds }) => {
            let actions = menus::update(
                &mut local.account.menus,
                menus::Message::Open {
                    target: menus::Target::ProfileMore(user_id),
                    position: iced::Point::new(bounds.x + bounds.width, bounds.y + bounds.height),
                },
                app,
                false,
            );
            if let Some(open) = &mut local.account.menus.open {
                open.top_right = true;
            }
            actions
        }
        // "Add role" in the popout's or the modal's roles section (#217): the roles menu,
        // its top left under the button's bottom left, over the profile.
        Message::Profile(profile_popout::Message::AddRole {
            guild_id,
            user_id,
            bounds,
        })
        | Message::ProfileModal(profile_modal::Message::AddRole {
            guild_id,
            user_id,
            bounds,
        }) => menus::update(
            &mut local.account.menus,
            menus::Message::Open {
                target: if app.session.user().is_some_and(|me| me.id == user_id)
                    && !app
                        .guilds
                        .guild_permissions(user_id, guild_id)
                        .contains(fluxer_proto::Permissions::MANAGE_ROLES)
                {
                    menus::Target::SelfAssignableRoles { guild_id, user_id }
                } else {
                    menus::Target::ManageRoles { guild_id, user_id }
                },
                position: iced::Point::new(bounds.x, bounds.y + bounds.height),
            },
            app,
            false,
        ),
        Message::TextSelection(event) => {
            match event {
                // A press anywhere clears the selection (a press on text starts a new one
                // right after).
                text_selection::Root::Pressed => {
                    clear_text_selection(local);
                }
                text_selection::Root::Released => {
                    local.account.messages.end_selection_drag();
                    local.account.threads.panel.chat.end_selection_drag();
                }
                // The shell copies (`selected_text`).
                text_selection::Root::Copy => {}
            }
            Vec::new()
        }
        // The hover bar's Add reaction and the menu's "Other reaction…" open the picker.
        Message::Messages(messages::Message::Actions(message)) => {
            let opened = match &message {
                message_actions::Message::OpenMenu { message_id, .. } => Some(*message_id),
                _ => None,
            };
            let outcome = messages::actions(&mut local.account.messages, message, app);
            // A right click on the message holding the selection: the menu offers "Copy".
            if let Some(message_id) = opened {
                let copy = selected_text_in(local, app, Some(message_id));
                if let Some(menu) = &mut local.account.messages.actions.menu {
                    menu.copy = copy;
                }
            }
            let mut actions = Vec::new();
            if let Some(open) = outcome.picker {
                actions = expressions::update(&mut local.expressions, open, app);
                expression_buttons(local);
            }
            // The bar's and the menu's "Create thread" open the create pane (Text chat 31).
            if let Some((channel_id, message_id)) = outcome.create_thread {
                actions.extend(threads::update(
                    &mut local.account.threads,
                    threads::Message::StartCreate {
                        channel_id,
                        message_id: Some(message_id),
                    },
                    app,
                ));
            }
            actions.extend(outcome.actions);
            actions
        }
        // The DM welcome's friend buttons: Shift skips the confirms that let it.
        Message::Dms(dms::Message::Friend(button))
        | Message::Messages(messages::Message::Dms(dms::Message::Friend(button))) => button
            .action(local.account.messages.actions.shift)
            .into_iter()
            .collect(),
        Message::Dms(message) | Message::Messages(messages::Message::Dms(message)) => {
            dms::update(&mut local.account.dms, message, app)
        }
        // A row's menu is the member menu, with the community's context (Server
        // administration 28).
        Message::MembersPage(members_page::Message::RowMenu { user_id, position }) => {
            local.account.members_page.popup = None;
            match app.admin.members_page.as_ref() {
                Some(page) => menus::update(
                    &mut local.account.menus,
                    menus::Message::Open {
                        target: members_page::row_target(page.guild_id, user_id),
                        position,
                    },
                    app,
                    local.account.messages.actions.shift,
                ),
                None => Vec::new(),
            }
        }
        // `openFromElementBottomRight`: the menu opens under the "…", their right edges
        // aligned, whatever menu was open (one a right click opened on the row included).
        Message::MembersPage(members_page::Message::RowMore { user_id, bounds }) => {
            local.account.members_page.popup = None;
            match app.admin.members_page.as_ref() {
                Some(page) => {
                    let told = menus::update(
                        &mut local.account.menus,
                        menus::Message::Open {
                            target: members_page::row_target(page.guild_id, user_id),
                            position: members_page::below_right(bounds),
                        },
                        app,
                        local.account.messages.actions.shift,
                    );
                    if let Some(open) = &mut local.account.menus.open {
                        open.top_right = true;
                    }
                    told
                }
                None => Vec::new(),
            }
        }
        Message::MembersPage(message) => members_page::update(
            &mut local.account.members_page,
            message,
            app,
            app.utc_offset(),
        ),
        Message::Friends(message) => friends::update(
            &mut local.account.friends,
            message,
            app,
            local.account.messages.actions.shift,
        ),
        Message::Leave(message) => modals::leave::update(&mut local.account.leave, message, app),
        Message::DuplicateChannel(message) => {
            modals::duplicate_channel::update(&mut local.account.duplicate_channel, message, app)
        }
        Message::Invite(message) => modals::invite::update(&mut local.account.invite, message, app),
        Message::VoiceNote(message) => {
            let model = flaxative_core::selectors::voice_note::voice_modal(app);
            if matches!(message, voice_note::Message::TogglePlay) {
                local
                    .account
                    .voice_note
                    .toggled(model.as_ref(), std::time::Instant::now());
            }
            match &model {
                Some(model) => voice_note::update(&mut local.account.voice_note, message, model),
                None if message == voice_note::Message::DismissFailure => {
                    vec![UserAction::VoiceNote(
                        flaxative_core::chat::voice_note::VoiceNoteAction::DismissFailure,
                    )]
                }
                None => Vec::new(),
            }
        }
        Message::AddGuild(message) => {
            if matches!(message, modals::add_guild::Message::OpenMenu(_)) {
                local.account.menus.open = None;
                local.participant_menu = None;
                local.stream_menu = None;
            }
            modals::add_guild::update(&mut local.account.add_guild, message, app)
        }
        Message::Report(message) => modals::report::update(message, app),
        Message::QuickSwitcher(message) => {
            quick_switcher::update(&mut local.switcher, message, app)
        }
        // "React to post" in a post's full view (Text chat 45).
        Message::Messages(messages::Message::PostActions(
            forum::post_actions::Message::React { post, anchor },
        )) => update(
            local,
            Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
                messages::Message::PostActions(forum::post_actions::Message::React {
                    post,
                    anchor,
                }),
            ))),
            app,
        ),
        // A message author or a user mention was right-pressed: their menu (Daily use 31).
        Message::Messages(messages::Message::OpenUserMenu {
            user_id,
            channel_id,
            message,
            position,
        })
        | Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::OpenUserMenu {
                user_id,
                channel_id,
                message,
                position,
            },
        ))) => {
            let context = match message {
                Some(message_id) => menus::user::author(app, user_id, channel_id, message_id),
                None => menus::user::mention(app, user_id, channel_id),
            };
            update(
                local,
                Message::Menus(menus::Message::Open {
                    target: menus::Target::User(context),
                    position,
                }),
                app,
            )
        }
        Message::Messages(messages::Message::RichText {
            event: crate::widgets::rich_text::Message::UserMenu { user_id, position },
            ..
        }) => match app.ui.selected_channel {
            Some(channel_id) => update(
                local,
                Message::Messages(messages::Message::OpenUserMenu {
                    user_id,
                    channel_id,
                    message: None,
                    position,
                }),
                app,
            ),
            None => Vec::new(),
        },
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::RichText {
                event: crate::widgets::rich_text::Message::UserMenu { user_id, position },
                ..
            },
        ))) => match app.chat.threads.open_panel {
            Some(channel_id) => update(
                local,
                Message::Messages(messages::Message::OpenUserMenu {
                    user_id,
                    channel_id,
                    message: None,
                    position,
                }),
                app,
            ),
            None => Vec::new(),
        },
        Message::Messages(message) => messages::update(&mut local.account.messages, message, app),
        // The message menu, the forward modal, the confirms and the picker a row of the
        // thread panel opens are the screen's, drawn over everything, as for the channel's
        // rows (they act on the channel and message they name); only the hover over its
        // bars stays the panel's (#849: the panel's menu was set and never drawn).
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Actions(message),
        ))) if !matches!(
            message,
            message_actions::Message::BarHovered { .. }
                | message_actions::Message::QuickReactionHovered { .. }
        ) =>
        {
            route(
                local,
                Message::Messages(messages::Message::Actions(message)),
                app,
            )
        }
        // The panel's rows play their avatars on hover like the channel's.
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Hovered { message, entered },
        ))) => update(
            local,
            Message::Messages(messages::Message::Hovered { message, entered }),
            app,
        ),
        // The reactors and poll voters modals are the screen's, opened from either message view.
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            message @ (messages::Message::Reactions {
                event: crate::widgets::message_content::reactions::Message::OpenReactors(_),
                ..
            }
            | messages::Message::Poll {
                event: crate::widgets::message_content::poll::Message::Voters(_),
                ..
            }),
        ))) => match app.chat.threads.open_panel {
            Some(thread) => messages::update_in(&mut local.account.messages, message, app, thread),
            None => Vec::new(),
        },
        // "React to post" opens the emoji picker on the post's starter (Text chat 45).
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::PostActions(forum::post_actions::Message::React { post, anchor }),
        ))) => {
            let open = expressions::Message::Open {
                target: flaxative_core::chat::PickTarget::Reaction {
                    channel_id: post,
                    message_id: post,
                },
                anchor: Some(anchor),
            };
            let actions = expressions::update(&mut local.expressions, open, app);
            expression_buttons(local);
            actions
        }
        // The announcement features are the screen's, from either message view.
        Message::Announcements(message)
        | Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::Announcements(message),
        ))) => announcements::update(
            &mut local.account.messages.announcements,
            message,
            app,
            local.account.messages.actions.shift,
        ),
        Message::Threads(message) => threads::update(&mut local.account.threads, message, app),
        // The new post's "Add emoji" opens the expression picker on its body, the selected
        // channel's draft (Text chat 46).
        Message::Forum(forum::Message::Composer(forum::composer::Message::Emoji(anchor))) => {
            if let Some(channel) = forum::selected_forum(app) {
                local
                    .expressions
                    .toggle(channel, expressions::Tab::Emojis, Some(anchor));
            }
            expression_buttons(local);
            Vec::new()
        }
        // The new post's body is the screen's composer, which follows the forum's draft.
        Message::Forum(forum::Message::Composer(message)) => forum::composer::update(
            &mut local.account.forum.composer,
            Some(&mut local.account.messages.composer),
            message,
            app,
            std::time::Instant::now(),
        ),
        Message::ExternalLink(message) => modals::external_link::update(&mut local.links, message),
        Message::Forum(message) => forum::update(&mut local.account.forum, message, app),
        // The toolbar's star and "Forward media" open their modals over the lightbox
        // (Daily use 37a); Shift skips the confirm of "Delete attachment".
        Message::MediaViewer(message) => {
            let outcome = media_viewer::act(
                &mut local.media.viewer,
                message,
                app,
                local.account.messages.actions.shift,
            );
            match outcome.open {
                Some(media_viewer::Open::SavedMedia(form)) => {
                    local.account.saved_media = Some(form)
                }
                Some(media_viewer::Open::Forward(form)) => {
                    local.account.messages.actions.forward = Some(form);
                }
                None => {}
            }
            outcome.actions
        }
        Message::SavedMedia(message) => {
            modals::add_saved_media::update(&mut local.account.saved_media, message)
        }
        Message::OpenParticipantMenu {
            user_id,
            connection_id,
            position,
        } => {
            local.stream_menu = None;
            local.account.menus.open = None;
            local.participant_menu = Some(participant_menu::State {
                user_id,
                connection_id,
                position,
                submenu: None,
                surface: participant_menu::Surface::List,
            });
            Vec::new()
        }
        Message::ParticipantMenu(message) => {
            let shift = local.account.messages.actions.shift;
            let mut actions: Vec<UserAction> =
                participant_menu::update(&mut local.participant_menu, message, app)
                    .into_iter()
                    .filter_map(|action| match action {
                        // "Change friend nickname" opens its modal, which sends the action,
                        // as from the user menu (#636).
                        UserAction::Friend {
                            action: flaxative_core::FriendAction::SetNickname(user_id, current),
                            ..
                        } => {
                            local.account.menus.nickname =
                                Some(modals::friend_nickname::Form::open(user_id, current));
                            None
                        }
                        // A relationship row asks first; Shift skips that where it may.
                        other => Some(menus::with_shift(other, shift)),
                    })
                    .collect();
            mentioned(local, app, &mut actions);
            actions
        }
        // The "⋯" of a video tile or a right-click on a tile: the participant menu of that
        // connection, with the call tile's rows (Camera plan, Task 16).
        Message::Call(call::Message::OpenParticipantMenu {
            user_id,
            connection_id,
            position,
        }) => {
            let actions = route(
                local,
                Message::OpenParticipantMenu {
                    user_id,
                    connection_id: Some(connection_id),
                    position,
                },
                app,
            );
            if let Some(menu) = local.participant_menu.as_mut() {
                menu.surface = participant_menu::Surface::CallTile;
            }
            actions
        }
        // The camera tiles the call view draws (Camera spec §9), told once each time they
        // change; a report from a view no longer on screen is late and ignored.
        Message::Call(call::Message::ShownCameras(shown)) => {
            if call::on_screen(app, &local.call) {
                local.call.report_cameras(shown).into_iter().collect()
            } else {
                Vec::new()
            }
        }
        Message::Call(call::Message::OpenStreamMenu { key, position })
        | Message::Calls(calls::Message::Controls(call::Message::OpenStreamMenu {
            key,
            position,
        })) => {
            local.participant_menu = None;
            local.account.menus.open = None;
            local.stream_menu = Some(stream_menu::State {
                key,
                position,
                submenu: None,
            });
            Vec::new()
        }
        // "Show large": the call view's own state, as the tile's click.
        Message::StreamMenu(stream_menu::Message::ShowLarge) => {
            if let Some(menu) = local.stream_menu.take() {
                local.call.focus_stream(app, &menu.key);
            }
            Vec::new()
        }
        Message::StreamMenu(message) => stream_menu::update(&mut local.stream_menu, message),
        Message::Call(call::Message::FocusParticipant {
            channel_id,
            participant,
        }) => {
            local.call.focus_participant(app, channel_id, participant);
            Vec::new()
        }
        Message::Call(call::Message::BackToGrid(channel_id)) => {
            local.call.back_to_grid(app, channel_id);
            Vec::new()
        }
        Message::Call(call::Message::FocusStream(key)) => {
            local.call.focus_stream(app, &key);
            Vec::new()
        }
        // A stream tile's spectators: their popout, and a row opening a profile (Daily use 38).
        Message::Call(call::Message::Spectators(message))
        | Message::Calls(calls::Message::Controls(call::Message::Spectators(message))) => {
            call::spectators::update(&mut local.spectators, message)
        }
        // A channel, category, guild (Daily use 29), user or DM menu (Daily use 31) opens
        // alone.
        Message::Menus(message) => {
            let target = local.account.menus.open.as_ref().map(|open| open.target);
            if matches!(message, menus::Message::Open { .. }) {
                local.participant_menu = None;
                local.stream_menu = None;
                local.account.add_guild.menu = None;
            }
            let mut actions = menus::update(
                &mut local.account.menus,
                message,
                app,
                local.account.messages.actions.shift,
            );
            saved_media_from_menu(local, app, &mut actions);
            mentioned(local, app, &mut actions);
            // "Invite people" / "Invite members" open the invite modal afresh (Daily use
            // 34b).
            modals::invite::open_on(&mut local.account.invite, &actions);
            // "Notification settings" opens the guild's modal (Daily use 30); the store
            // still hears of it, and ignores it.
            modals::notification_settings::open_on(
                &mut local.account.menus.notification_settings,
                &actions,
            );
            // "Edit community profile" opens its sheet (member cosmetics plan Task 30); the
            // store fetches what the picker lists.
            modals::community_profile::open_on(&mut local.account.community_profile, &actions);
            // The voice channel context-menu "Open chat" and the hover icon use one
            // nonjoining action, including shortcuts whose owning guild differs.
            actions
                .into_iter()
                .flat_map(|action| match action {
                    UserAction::SelectChannel(channel)
                        if target == Some(menus::Target::Channel(channel))
                            && app.channels.by_id.get(&channel).is_some_and(|channel| {
                                channel.r#type == fluxer_proto::ChannelType::GuildVoice
                            }) =>
                    {
                        voice_channel_action(local, app, channel, VoiceChannelAction::OpenChat)
                    }
                    other => vec![other],
                })
                .collect()
        }
        Message::FriendNickname(message) => {
            modals::friend_nickname::update(&mut local.account.menus.nickname, message)
        }
        Message::NotificationSettings(message) => modals::notification_settings::update(
            &mut local.account.menus.notification_settings,
            message,
            app,
        ),
        Message::CommunityProfile(message) => {
            // The "Your banner" card's picture under the pointer plays (personal name
            // banners); the shell stamped the clock before this update.
            if let modals::community_profile::Message::Card(personal_banner::Message::Hover(
                entered,
            )) = &message
            {
                if *entered {
                    local.media.hover(media::Hovered::PersonalBanner);
                } else {
                    local.media.unhover(media::Hovered::PersonalBanner);
                }
            }
            modals::community_profile::update(&mut local.account.community_profile, message, app)
        }
        Message::StatusPopout(message) => {
            let copy = matches!(
                message,
                status_popout::Message::CopyUserId | status_popout::Message::CopyBuildInfo
            );
            let actions = status_popout::update(&mut local.account.status, message, app);
            // `TextCopyCommands.copy` toasts "Copied to clipboard" (`UserAreaPopout.tsx:447-452`).
            if copy && !actions.is_empty() {
                local
                    .account
                    .menus
                    .show_toast(menus::guild::COPIED_TO_CLIPBOARD);
            }
            actions
        }
        // The emoji button opens the picker's emoji tab to pick one (Daily use 32).
        Message::CustomStatus(message) => {
            let outcome =
                modals::custom_status::update(&mut local.account.status.custom_status, message);
            if let Some(anchor) = outcome.pick_emoji {
                local.expressions.open_pick_one(anchor, app);
                expression_buttons(local);
            }
            if local.account.status.custom_status.is_none() && local.expressions.pick_one() {
                local.expressions.close();
            }
            outcome.actions
        }
        Message::ToggleDevices {
            channel_id,
            user_id,
        } => {
            local.sidebar.voice.toggle(channel_id, user_id);
            Vec::new()
        }
        Message::VoiceGameInView {
            channel_id,
            user_id,
            in_view,
        } => {
            local
                .sidebar
                .voice
                .set_game_in_view(channel_id, user_id, in_view);
            Vec::new()
        }
        // A spoiler of the popout's bio (#218).
        Message::Profile(profile_popout::Message::Spoiler(index)) => {
            if let Some(popout) = flaxative_core::selectors::profile::popout(app) {
                local
                    .account
                    .profile_modal
                    .toggle_bio_spoiler(popout.user_id, index);
            }
            Vec::new()
        }
        Message::Profile(profile_popout::Message::BannerHovered(entered)) => {
            if entered {
                local.media.hover(media::Hovered::ProfileBanner);
            } else {
                local.media.unhover(media::Hovered::ProfileBanner);
            }
            Vec::new()
        }
        // "View full profile", the avatar or the name: the modal (Daily use 38).
        Message::Profile(profile_popout::Message::ViewFullProfile) => {
            flaxative_core::selectors::profile::popout(app)
                .map(|popout| flaxative_core::selectors::profile::view_full_profile(&popout))
                .into_iter()
                .collect()
        }
        Message::Profile(profile_popout::Message::Voice {
            guild_id,
            channel_id,
        }) => {
            let mut actions = vec![UserAction::CloseProfile];
            actions.extend(profile_modal::go_to_voice(guild_id, channel_id));
            actions
        }
        Message::ProfileModal(message) => {
            profile_modal::update(&mut local.account.profile_modal, message, app)
        }
        Message::StreamHover(message) => stream_hover::update(&mut local.stream_hover, message),
        // A press on the profile's backdrop right after the press on a streaming row that
        // opened the profile: the second press of a double click, which watches.
        Message::Profile(profile_popout::Message::Close) => {
            let mut actions = vec![UserAction::CloseProfile];
            actions.extend(
                local
                    .stream_hover
                    .backdrop_press(app)
                    .map(stream_hover::watch_actions)
                    .unwrap_or_default(),
            );
            actions
        }
        Message::Hover(target) => {
            local.media.hover(target);
            row_hover(app, target, true)
        }
        Message::Unhover(target) => {
            local.media.unhover(target);
            row_hover(app, target, false)
        }
        Message::MemberListScrolled(viewport) => {
            local.member_list.scrolled(viewport);
            local.media.member_list_scrolled();
            Vec::new()
        }
        Message::MemberListActivityExpanded(expanded) => {
            local.member_list.set_activity_expanded(expanded);
            Vec::new()
        }
        Message::MemberListGameExpanded { key, expanded } => {
            local.member_list.set_game_expanded(key, expanded);
            Vec::new()
        }
        Message::ScreenShare(message)
        | Message::Call(call::Message::ScreenShare(message))
        | Message::Voice(voice_panel::Message::ScreenShare(message))
        | Message::Calls(calls::Message::Controls(call::Message::ScreenShare(message))) => {
            screenshare::update(&mut local.screenshare, message, app)
        }
        Message::Camera(message)
        | Message::Call(call::Message::Camera(message))
        | Message::Voice(voice_panel::Message::Camera(message))
        | Message::Calls(calls::Message::Controls(call::Message::Camera(message))) => {
            call::camera_menu::update(&mut local.camera, message, app)
        }
        Message::CameraPreview(message) => camera_preview::update(message),
        // The buttons are not there on an instance without the soundboard (#1407).
        Message::Call(call::Message::OpenSoundboard)
        | Message::Voice(voice_panel::Message::OpenSoundboard(_))
            if !app.session.soundboard.is_supported() =>
        {
            Vec::new()
        }
        Message::Call(call::Message::OpenSoundboard) => soundboard::toggle(&mut local.soundboard),
        Message::Voice(voice_panel::Message::OpenSoundboard(bounds)) => {
            soundboard::toggle_at(&mut local.soundboard, Some(bounds))
        }
        Message::Soundboard(message) => soundboard::update(&mut local.soundboard, message, app),
        Message::Call(call::Message::ToggleChat) => {
            if voice_chat::preview_channel(app, local.account.voice_chat_preview).is_some() {
                close_voice_chat_preview(local);
            } else {
                local
                    .call
                    .toggle_chat(voice_chat::is_server_voice_call(app));
            }
            Vec::new()
        }
        // The shell turns the window's fullscreen on and off to match.
        Message::Call(call::Message::ToggleFullscreen) => {
            local.call.fullscreen = !local.call.fullscreen;
            Vec::new()
        }
        Message::ToggleMembers
            if local.call.server_voice_chat_open
                && voice_chat::uses_server_chat(app, local.account.voice_chat_preview) =>
        {
            // The chat and member list share the same right sidebar in a server voice call.
            // Selecting the member-list button closes chat before opening the list.
            let (chat_open, toggle_members) = voice_chat::toggle_members(app.ui.member_list_open);
            close_voice_chat_preview(local);
            local.call.server_voice_chat_open = chat_open;
            if toggle_members {
                vec![UserAction::ToggleMemberList]
            } else {
                Vec::new()
            }
        }
        // The bar's "More options" menu (#935).
        Message::Call(call::Message::OpenMoreOptions(at))
        | Message::Calls(calls::Message::Controls(call::Message::OpenMoreOptions(at))) => {
            local.call.more_options = Some(at);
            Vec::new()
        }
        Message::Call(call::Message::CloseMoreOptions) => {
            local.call.more_options = None;
            Vec::new()
        }
        // "Show my own camera" and its "Hide your own camera?" (Camera plan, Task 16).
        Message::Call(
            message @ (call::Message::SetShowOwnCamera(_) | call::Message::HideOwnCamera(_)),
        ) => call::more_options::update(&mut local.call, message, app),
        Message::Call(
            message @ (call::Message::SetGridView(_) | call::Message::SetShowNonVideo(_)),
        ) => {
            local.call.more_options = None;
            if matches!(message, call::Message::SetGridView(_)) {
                local.call.reset_stage();
            }
            message.into_action().into_iter().collect()
        }
        Message::Call(call::Message::MembersRowScrolled(offset)) => {
            local.call.members_row_offset = offset;
            Vec::new()
        }
        Message::Call(call::Message::FocusBodyScrolled(offset)) => {
            local.call.focus_body_offset = offset;
            Vec::new()
        }
        Message::Call(call::Message::ToggleParticipants) => {
            local.call.participants_hidden = !local.call.participants_hidden;
            Vec::new()
        }
        // A video tile's info mark and its panel (#1166).
        Message::Call(call::Message::Details(message))
        | Message::Calls(calls::Message::Controls(call::Message::Details(message)))
        | Message::Pip(call::pip::Message::Details(message))
        | Message::StreamDetails(message) => {
            call::stream_details::update(&mut local.stream_details, message, app)
        }
        Message::Pip(call::pip::Message::OpenMenu(at)) => {
            local.call.pip_menu = Some(at);
            Vec::new()
        }
        // The card's expand button: the call, this stream pinned, in fullscreen (#934). The
        // shell turns the window's fullscreen on to match.
        Message::Pip(call::pip::Message::Expand { channel_id, key }) => {
            local.call.pip_menu = None;
            local.call.expand(channel_id, key);
            let mut actions = vec![UserAction::SelectChannel(channel_id)];
            // In the grid the stream would be one tile of many: back to focus, as going to
            // a watched stream does in the original (`applyStreamWatchFocus`, #935).
            if app.machine.voice.settings.video.call_layout
                == flaxative_core::voice::CallLayout::Grid
            {
                actions.push(UserAction::SetVoiceSetting(
                    flaxative_core::voice::VoiceSettingChange::CallLayout(
                        flaxative_core::voice::CallLayout::Focus,
                    ),
                ));
            }
            actions
        }
        Message::Pip(message) => {
            local.call.pip_menu = None;
            message.into_action().into_iter().collect()
        }
        // A pin, a search result or an inbox entry answers as its message does in its
        // channel (#848, #849); a right click opens the screen's message menu.
        Message::Pins(pins::Message::Row {
            channel_id,
            message_id,
            event,
        })
        | Message::Inbox(inbox::Message::Row {
            channel_id,
            message_id,
            event,
        }) => cards::row(local, app, (channel_id, message_id), event),
        Message::Search(search::Message::Row {
            channel_id,
            message_id,
            event,
        }) => {
            local.account.search.menu = None;
            cards::row(local, app, (channel_id, message_id), event)
        }
        Message::Pins(pins::Message::Menu {
            channel_id,
            message_id,
            position,
        }) => cards::menu(local, app, (channel_id, message_id), position),
        Message::Search(search::Message::Menu {
            channel_id,
            message_id,
            position,
        }) => {
            local.account.search.menu = None;
            cards::menu(local, app, (channel_id, message_id), position)
        }
        Message::Search(message) => search::update(&mut local.account.search, message, app),
        Message::Pins(message) => pins::update(message, app, &mut local.account.messages.actions),
        Message::Inbox(message) => inbox::update(message, app),
        Message::PopoutResize(message) => popout_resize::update(&mut local.popouts, message),
        Message::TogglePins => match (app.chat.pins.open, app.ui.selected_channel) {
            (Some(_), _) => vec![UserAction::ClosePins],
            (None, Some(channel)) => {
                let mut actions = Vec::new();
                if app.chat.inbox.open.is_some() {
                    actions.push(UserAction::CloseInbox);
                }
                actions.push(UserAction::OpenPins(channel));
                actions
            }
            (None, None) => Vec::new(),
        },
        Message::ToggleInbox => {
            if app.chat.inbox.open.is_some() {
                vec![UserAction::CloseInbox]
            } else {
                let mut actions = Vec::new();
                if app.chat.pins.open.is_some() {
                    actions.push(UserAction::ClosePins);
                }
                actions.push(UserAction::OpenInbox(
                    flaxative_core::chat::InboxTab::default(),
                ));
                actions
            }
        }
        Message::Voice(voice_panel::Message::ToggleDetails) => {
            local.sidebar.toggle_voice_details();
            Vec::new()
        }
        Message::ChannelListScrolled(offset) => {
            local.sidebar.scrolled(app.ui.selected_guild, offset);
            Vec::new()
        }
        Message::DropParticipant { user_id, from, to } => {
            participant_menu::drop_actions(app, user_id, from, to)
        }
        other => other.into_action().into_iter().collect(),
    }
}

/// A modal layer [`view`] draws over the main screen (`[role="dialog"][aria-modal="true"]`
/// in the original): while one is open the window's keybinds rest
/// (`shouldSuppressLocalShortcutForModalFocus`, Daily use 35). Every modal layer of
/// [`view`] has a variant here and a test in `tests/keybinds.rs`; a new modal adds both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Modal {
    FriendPicker,
    /// The group settings, with its "Crop group icon".
    GroupSettings,
    Reactors,
    PollVoters,
    AttachmentEdit,
    PollCreate,
    VoiceRefusal,
    /// A developer-mode "Debug …" dialog (#1243).
    RecordDebug,
    /// "Voice connection confirmation" (#1539).
    VoiceConnectionConfirm,
    ModerationFailure,
    UploadErrors,
    Report,
    NotificationSettings,
    /// "Edit community profile" (member cosmetics plan Task 30).
    CommunityProfile,
    Invite,
    AddGuild,
    /// "Create channel" and "Create category" (#663).
    ChannelCreate,
    /// "Duplicate channel" (Server administration 29).
    DuplicateChannel,
    Leave,
    CustomStatus,
    Update,
    AnnouncementFollow,
    CrosspostCard,
    /// The tag card of a chip (community tags, #1530).
    TagCard,
    Lightbox,
    Forward,
    /// The message confirms: the store's (delete, pin, block, …) and "Remove all reactions".
    MessageConfirm,
    SavedMedia,
    FullscreenVideo,
    InviteAccept,
    ExternalLink,
    ScreenSharePicker,
    FriendNickname,
    /// The full profile (Daily use 38).
    ProfileModal,
    /// "Change nickname", "Timeout" and "Ban member" of a member (Server administration 27).
    Moderation,
    /// "Custom date range" of the members page (Server administration 28).
    MembersDateRange,
    /// "Transfer community ownership" (Server administration 33), which the application
    /// shell draws over the screen (`app::view`).
    TransferOwnership,
    /// "Verify it's you" (Server administration 33), which the application shell draws over
    /// everything (`app::view`).
    Sudo,
    /// "Camera preview" (Camera plan, Task 14).
    CameraPreview,
    /// "Camera permission required" and the camera's "Something went wrong".
    CameraNotice,
    /// "Start voice call?", of "Confirm before starting calls" (Settings plan Task 19).
    CallConfirm,
    /// "Join voice channel", of "Confirm before joining voice channels" (Settings plan
    /// Task 20).
    JoinVoiceConfirm,
    /// "Your recovery kit" offered after a sign-up on a username instance (#1352), which the
    /// application shell draws over the screen (`app::view`).
    RecoveryKit,
}

impl Modal {
    /// Every modal layer.
    pub const ALL: [Self; 43] = [
        Self::FriendPicker,
        Self::GroupSettings,
        Self::Reactors,
        Self::PollVoters,
        Self::AttachmentEdit,
        Self::PollCreate,
        Self::VoiceRefusal,
        Self::RecordDebug,
        Self::VoiceConnectionConfirm,
        Self::ModerationFailure,
        Self::UploadErrors,
        Self::Report,
        Self::NotificationSettings,
        Self::CommunityProfile,
        Self::Invite,
        Self::AddGuild,
        Self::ChannelCreate,
        Self::DuplicateChannel,
        Self::Leave,
        Self::CustomStatus,
        Self::Update,
        Self::AnnouncementFollow,
        Self::CrosspostCard,
        Self::TagCard,
        Self::Lightbox,
        Self::Forward,
        Self::MessageConfirm,
        Self::SavedMedia,
        Self::FullscreenVideo,
        Self::InviteAccept,
        Self::ExternalLink,
        Self::ScreenSharePicker,
        Self::FriendNickname,
        Self::ProfileModal,
        Self::Moderation,
        Self::MembersDateRange,
        Self::TransferOwnership,
        Self::Sudo,
        Self::CameraPreview,
        Self::CameraNotice,
        Self::CallConfirm,
        Self::JoinVoiceConfirm,
        Self::RecoveryKit,
    ];

    /// Whether [`view`] draws this layer for `local` and `app`: the same models and states
    /// it draws from.
    #[must_use]
    pub fn is_open(self, local: &Local, app: &App) -> bool {
        match self {
            Self::FriendPicker => {
                dms::friend_picker::model(app, &local.account.dms.query).is_some()
            }
            Self::GroupSettings => local.account.dms.settings.is_some(),
            Self::Reactors => {
                modals::reactors::model(app).is_some() && local.account.messages.reactors_open()
            }
            Self::PollVoters => {
                modals::poll_voters::model(app).is_some() && local.account.messages.voters_open()
            }
            // Either composer's tray (#621).
            Self::AttachmentEdit => attachment_form(local).is_some(),
            Self::PollCreate => local.account.messages.composer.poll_form().is_some(),
            Self::VoiceRefusal => modals::voice_refusal::model(app).is_some(),
            Self::RecordDebug => modals::record_debug::model(app).is_some(),
            Self::VoiceConnectionConfirm => modals::voice_connection_confirm::model(app).is_some(),
            Self::ModerationFailure => flaxative_core::voice::moderation_failure(app).is_some(),
            Self::UploadErrors => modals::upload_errors::model(app).is_some(),
            Self::Report => modals::report::model(app).is_some(),
            Self::NotificationSettings => {
                modals::notification_settings::model(app, local).is_some()
            }
            Self::CommunityProfile => {
                modals::community_profile::model(app, &local.account.community_profile).is_some()
            }
            Self::Invite => modals::invite::model(app, &local.account.invite).is_some(),
            Self::AddGuild => modals::add_guild::model(app).is_some(),
            Self::ChannelCreate => modals::channel_create::model(app).is_some(),
            Self::DuplicateChannel => modals::duplicate_channel::model(app).is_some(),
            Self::Leave => modals::leave::model(app, &local.account.leave).is_some(),
            Self::CustomStatus => local.account.status.custom_status.is_some(),
            Self::Update => modals::update::model(app).is_some(),
            Self::AnnouncementFollow => local.account.messages.announcements.follow.is_some(),
            Self::CrosspostCard => local.account.messages.announcements.card.is_some(),
            Self::TagCard => tag_card::is_open(app, local.account.tag_card.as_ref()),
            Self::Lightbox => media_viewer::model(app, media_viewer::channel_policy(app)).is_some(),
            Self::Forward => local.account.messages.actions.forward.is_some(),
            Self::MessageConfirm => {
                message_actions::confirm::model(app, &local.account.messages.actions).is_some()
            }
            Self::SavedMedia => local.account.saved_media.is_some(),
            Self::FullscreenVideo => crate::widgets::video_player::fullscreen(app).is_some(),
            Self::InviteAccept => modals::invite_accept::model(app).is_some(),
            Self::ExternalLink => modals::external_link::model(app, &local.links).is_some(),
            Self::ScreenSharePicker => {
                screenshare::picker::model(app, &local.screenshare.picker).is_some()
            }
            Self::FriendNickname => local.account.menus.nickname.is_some(),
            Self::ProfileModal => flaxative_core::selectors::profile::profile_modal(app).is_some(),
            Self::Moderation => menus::moderation_open(app),
            Self::MembersDateRange => {
                local.account.members_page.date_range.is_some() && members_page::shown(app)
            }
            Self::TransferOwnership => modals::transfer_ownership::model(app).is_some(),
            Self::Sudo => modals::sudo::model(app, &local.sudo).is_some(),
            Self::CameraPreview => camera_preview::model(app, true).is_some(),
            Self::CameraNotice => camera_preview::notice_modal(app).is_some(),
            Self::CallConfirm => local.account.call_confirm.is_some(),
            Self::JoinVoiceConfirm => local.account.voice_join_confirm.is_some(),
            Self::RecoveryKit => {
                crate::screens::settings::recovery_kit_modal::open_over_screen(app)
            }
        }
    }
}

/// The modal layers open over the main screen, in [`Modal::ALL`]'s order.
#[must_use]
pub fn open_modals(local: &Local, app: &App) -> Vec<Modal> {
    Modal::ALL
        .into_iter()
        .filter(|modal| modal.is_open(local, app))
        .collect()
}

/// Draws the main screen. The sidebar width and the member list toggle are application
/// state and come with the model; the message view reads the store itself (it draws only
/// the messages that show, so it has no model of all of them) and its state in `local`.
/// So does the sidebar for who is in its voice channels and its collapsed categories, with
/// the shown devices in `local`.
///
/// A selected voice channel shows the call view instead of the message view: the call with
/// its chat in the right sidebar when the header's chat button is on, or "Join voice". A DM
/// with a call keeps the compact call above its chat.
pub fn view<'a>(
    model: &MainModel,
    rail: &RailModel,
    local: &'a Local,
    app: &'a App,
) -> Element<'a, Message> {
    view_with_split(model, rail, local, app, None)
}

/// Draws the main screen with an optional second existing desktop tab beside its channel
/// view. Both panes use the existing message and composer widgets.
pub fn view_with_split<'a>(
    model: &MainModel,
    rail: &RailModel,
    local: &'a Local,
    app: &'a App,
    split: Option<(
        u16,
        flaxative_core::desktop_tabs::DesktopTabSide,
        Element<'a, Message>,
    )>,
) -> Element<'a, Message> {
    let call = call::model(app);
    let channel_type = voice_chat::selected_kind(app);
    let preview = matches!(&call, Some(call::CallViewModel::Join(_)))
        && voice_chat::preview_channel(app, local.account.voice_chat_preview).is_some();
    let server_voice_chat = channel_type == Some(fluxer_proto::ChannelType::GuildVoice)
        && (matches!(&call, Some(call::CallViewModel::Call(_))) || preview);
    let chat_open = local.call.chat_open_for(server_voice_chat);
    let chat_placement = voice_chat::placement(
        channel_type,
        matches!(&call, Some(call::CallViewModel::Call(_))) || preview,
        chat_open,
    );
    let chat_button = (matches!(&call, Some(call::CallViewModel::Call(_))) || preview)
        .then_some(chat_open);
    let messages = || {
        messages::view_with_media(app, &local.account.messages, Some(&local.media))
            .map(Message::Messages)
    };
    let forum_open = forum::selected_forum(app);
    let middle: Element<'a, Message> = match &call {
        // A forum or media channel shows its posts in place of the messages (Text chat 45).
        None if let Some(id) = forum_open => forum::view(
            app,
            &local.account.forum,
            &local.account.messages.composer,
            Some(&local.media),
            id,
            (local.account.messages.now_unix, app.utc_offset()),
        )
        .map(Message::Forum),
        None => match calls::dm_header::row_model(app) {
            Some(row) => column![
                calls::dm_header::row_view(&row, &local.media).map(Message::Calls),
                messages()
            ]
            .into(),
            None => messages(),
        },
        Some(call::CallViewModel::Join(join)) if preview && chat_open => {
            call::preview_view(join, app, &local.media).map(Message::Call)
        }
        Some(call::CallViewModel::Join(join)) => {
            call::join_view(join, media::name_images(app, &local.media).as_ref()).map(Message::Call)
        }
        Some(call::CallViewModel::Call(model))
            if chat_placement == voice_chat::Placement::Stacked =>
        {
            with_soundboard(
                column![
                    call::compact::view(model, &local.media).map(Message::Call),
                    messages()
                ]
                .into(),
                local,
                app,
                true,
            )
        }
        Some(call::CallViewModel::Call(model)) => with_soundboard(
            call::view(model, &local.media, &local.call).map(Message::Call),
            local,
            app,
            false,
        ),
    };
    // Fullscreen: the call view alone, with the menus its bar opens and the camera's
    // preview and notices (the preview shows whenever the camera is open for it).
    if local.call.fullscreen
        && chat_placement != voice_chat::Placement::Stacked
        && matches!(call, Some(call::CallViewModel::Call(_)))
    {
        let middle = more_options_over(middle, local, app);
        let middle = match (
            &local.screenshare.menu,
            screenshare::menu(app, &local.screenshare),
        ) {
            (Some(state), Some(menu)) => {
                screenshare::view(middle, &menu, state, Message::ScreenShare)
            }
            _ => middle,
        };
        let middle = camera_menu_over(middle, local, app);
        // The call view is the window: the soundboard's dialogs go over it.
        return with_soundboard_dialog(camera_over(middle, local, app), local, app);
    }
    let panel = threads::panel::view(
        app,
        &local.account.threads,
        Some(&local.media),
        |message| Message::Threads(threads::Message::Panel(message)),
        |message| Message::Threads(threads::Message::Create(message)),
    );
    let mut tools = header_tools(model, app);
    // The glass's scope badge, and its menu open (#395).
    tools.search_scope = tools.search.and_then(|_| {
        search::bar::scope(
            app,
            local.account.search.menu == Some(search::Menu::BarScope),
        )
    });
    let update = flaxative_core::selectors::update_button(app);
    // Under the client's title bar the update button is the bar's (#1500).
    let update_tool = || {
        update
            .as_ref()
            .filter(|_| !crate::widgets::title_bar::bar_drawn())
            .map(|button| {
                update_button::view_with(
                    button,
                    matches!(call, Some(call::CallViewModel::Call(_))),
                    update_button::Spin {
                        elapsed: local.media.elapsed,
                        // "Reduce motion" (Settings plan Task 19).
                        reduced_motion: media::reduced_motion(app),
                    },
                )
            })
    };
    // The search results replace the member list while they are open; the member list
    // makes way for the thread panel (`GuildChannelView.tsx:566`).
    let sidebar = voice_chat::sidebar(
        chat_placement,
        app.chat.search.open,
        model.members.is_some() && panel.is_none() && forum_open.is_none(),
    );
    let right: Option<Element<'a, Message>> = match sidebar {
        voice_chat::Sidebar::VoiceChat => {
            Some(container(messages()).width(Fill).height(Fill).into())
        }
        voice_chat::Sidebar::Search => Some(
            search::results::view(
                &search::results::model(app),
                &local.account.search,
                card_ctx(local, app),
            )
            .map(Message::Search),
        ),
        voice_chat::Sidebar::Members => model.members.as_ref().map(|members| {
            member_list::view(
                app,
                members,
                &local.media,
                &local.fonts,
                &local.member_list,
                app.ui.selected_guild,
                app.ui.selected_channel,
            )
        }),
        voice_chat::Sidebar::Empty => None,
    };
    let mut header_model = model.header.clone();
    if server_voice_chat && chat_open {
        // Chat replaces the member-list presentation in this call-local sidebar without
        // changing the user's ordinary member-list preference.
        header_model.members_open = false;
    }
    let channel_header = |tools: header::Tools<'_>| {
        header::view(
            &header_model,
            app.ui.selected_channel.and_then(|channel| {
                Some((FavoriteActor::of(app)?, flaxative_core::settings::favorite_channel_toggle(app, channel)?))
            }),
            chat_button,
            &calls::dm_header::buttons(app),
            tools,
            dms::header_model(app).as_ref(),
            threads::crumb::model(app).as_ref(),
            &local.media,
            media::name_images(app, &local.media).as_ref(),
            update_tool(),
        )
    };
    // Beside the thread panel the header makes room for the channel's name, more so when
    // it is narrow (`.headerContainerThreadPanelOpen`, #656).
    let channel_header = if panel.is_some() {
        crate::widgets::width_switch::width_switch(
            header::NARROW_MAX,
            channel_header(header::Tools {
                thread_panel: Some(header::PanelHeader::Wide),
                ..tools
            }),
            channel_header(header::Tools {
                thread_panel: Some(header::PanelHeader::Narrow),
                ..tools
            }),
        )
    } else {
        crate::widgets::width_switch::width_switch(
            header::COMPACT_MAX,
            channel_header(tools),
            channel_header(header::Tools { compact: true, ..tools }),
        )
    };
    let favorites_open = local.account.favorites_open && rail_model::show_favorites(app);
    let spaces = Spaces::of(
        crate::theme::view_theme().skin().as_deref(),
        model.sidebar.dms.is_some() && !favorites_open,
        sidebar == voice_chat::Sidebar::Search,
    );
    let conversation: Element<'a, Message> = match right {
        Some(right) if sidebar == voice_chat::Sidebar::VoiceChat => {
            let manual = local
                .settings
                .custom_theme
                .as_ref()
                .and_then(|theme| theme.voice_chat_width);
            resizable_split(
                middle,
                right,
                voice_chat::width(manual, local.call.voice_chat_width),
                (voice_chat::WIDTH_MIN, voice_chat::WIDTH_MAX),
                Message::VoiceChatResized,
            )
            .trailing()
            .gap(spaces.side)
            .narrow_fallback(false)
            .into()
        }
        right => row![middle].push(right).spacing(spaces.side).into(),
    };
    let content = column![channel_header, conversation].spacing(spaces.header);
    let content: Element<'a, Message> = if let Some((ratio, focused, right_pane)) = split {
        let content: Element<'a, Message> = iced::widget::mouse_area(content)
            .on_press(Message::SplitAction(
                flaxative_core::desktop_tabs::DesktopTabAction::FocusSplit(
                    flaxative_core::desktop_tabs::DesktopTabSide::Left,
                ),
            ))
            .into();
        let right_pane: Element<'a, Message> = iced::widget::mouse_area(right_pane)
            .on_press(Message::SplitAction(
                flaxative_core::desktop_tabs::DesktopTabAction::FocusSplit(
                    flaxative_core::desktop_tabs::DesktopTabSide::Right,
                ),
            ))
            .into();
        let window_width = app
            .machine
            .settings
            .as_ref()
            .map_or(1280_u32, |settings| settings.window.w);
        let width = window_width
            .saturating_sub(u32::from(model.sidebar.width))
            .saturating_sub(120);
        let width = width.clamp(560, 2400);
        let right_width = (width.saturating_mul(u32::from(ratio.clamp(200, 800))) / 1000)
            .clamp(280, width.saturating_sub(280));
        let right_width = u16::try_from(right_width).unwrap_or(640);
        resizable_split(
            content,
            right_pane,
            right_width,
            (280, u16::try_from(width.saturating_sub(280)).unwrap_or(2000)),
            move |asked| {
                let ratio = (u32::from(asked).saturating_mul(1000) / width).clamp(200, 800);
                Message::SplitAction(
                    flaxative_core::desktop_tabs::DesktopTabAction::SetSplitRatio(
                        u16::try_from(ratio).unwrap_or(500),
                    ),
                )
            },
        )
        .trailing()
        .gap(spaces.thread)
        .narrow_fallback(focused == flaxative_core::desktop_tabs::DesktopTabSide::Right)
        .window_width(u16::try_from(window_width).unwrap_or(1280))
        .known_narrow(
            app.machine
                .settings
                .as_ref()
                .is_some_and(|settings| settings.desktop_tabs.split_is_narrow),
        )
        .on_narrow_change(|narrow| {
            Message::SplitAction(
                flaxative_core::desktop_tabs::DesktopTabAction::SetSplitNarrow(narrow),
            )
        })
        .into()
    } else {
        content.into()
    };
    // A community's members page takes the channel view's place, header included (Server
    // administration 28); the friends page too (Daily use 33).
    let members_shown = members_page::shown(app)
        .then(|| flaxative_core::admin::members::page_model(app))
        .flatten();
    let content: Element<'a, Message> = if let Some(page) = &members_shown {
        let menu_user = match local.account.menus.open.as_ref().map(|open| open.target) {
            Some(menus::Target::User(context)) if context.guild_id == Some(page.guild_id) => {
                Some(context.user_id)
            }
            _ => None,
        };
        column![
            header::members_page(tools.inbox_open, update_tool()),
            members_page::view(
                app,
                page,
                &local.account.members_page,
                &local.media,
                menu_user,
                app.utc_offset(),
            )
            .map(Message::MembersPage),
        ]
        .spacing(spaces.header)
        .into()
    } else if friends::shown(app, &local.account.friends) {
        friends::view(app, &local.account.friends, &local.media).map(Message::Friends)
    } else {
        content
    };
    let panel_open = panel.is_some();
    let content: Element<'a, Message> = match panel {
        Some(panel) => resizable_split(
            content,
            panel,
            local.account.threads.panel.width,
            (threads::panel::WIDTH_MIN, threads::panel::WIDTH_MAX),
            |width| {
                Message::Threads(threads::Message::Panel(threads::panel::Message::Resized(
                    width,
                )))
            },
        )
        .trailing()
        .gap(spaces.thread)
        .into(),
        None => content,
    };
    let rail = guild_rail::view(
        rail,
        &local.media,
        local.account.add_guild.menu.is_some(),
        media::name_images(app, &local.media).as_ref(),
        // Enter and Space are the layer's over the rail (#1576 review).
        !app.switcher.open && open_modals(local, app).is_empty(),
        favorites_open,
    );
    let (lists, user_area) = sidebar::view(
        &model.sidebar,
        &model.user,
        app,
        &local.sidebar,
        local.account.favorite_category_draft.as_ref(),
        favorites_open,
        &local.media,
        local.account.messages.now_unix.checked_mul(1000),
        local.soundboard.open && local.soundboard.anchor.is_some(),
        model.call_elsewhere.as_ref(),
        local
            .account
            .menus
            .open
            .as_ref()
            .map(|open| open.target),
        friends::shown(app, &local.account.friends),
    );
    let split = |navigation: Element<'a, Message>| {
        resizable_split(
            navigation,
            content,
            model.sidebar.width,
            (SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX),
            Message::SidebarResized,
        )
        .gap(spaces.lists)
    };
    let areas: Element<'a, Message> = if spaces.user_area_spans {
        let navigation =
            column![row![rail, lists].spacing(spaces.rail), user_area].spacing(spaces.user_area);
        split(navigation.into()).beside(spaces.rail_beside()).into()
    } else {
        let lists = column![lists, user_area].spacing(spaces.user_area);
        match spaces.rail_side {
            RailSide::Left => split(row![rail, lists].spacing(spaces.rail).into())
                .beside(spaces.rail_beside())
                .into(),
            RailSide::Right => row![split(lists.into()), rail].spacing(spaces.rail).into(),
            RailSide::Top => column![rail, split(lists.into())]
                .spacing(spaces.rail)
                .into(),
            RailSide::Bottom => column![split(lists.into()), rail]
                .spacing(spaces.rail)
                .into(),
        }
    };
    let screen_row = container(areas)
        .padding(spaces.outer)
        .style(crate::theme::skin::surface(Part::AppLayout, |_| {
            container::Style::default()
        }));
    // The streaming privacy bar across the top (Settings plan Task 22). The column always
    // has its two children, so the screen keeps its widget state when the bar comes and goes.
    let bar: Element<'a, Message> = match streamer_bar::view(app) {
        Some(bar) => bar.map(|_| Message::TurnOffStreamingPrivacy),
        None => iced::widget::space().height(0).into(),
    };
    let screen = column![bar, screen_row].width(Fill).height(Fill);
    // Under a modal (the quick switcher's included) nothing of the screen floats over it
    // (the hover bar of a message is an overlay, which a stack draws over every layer) or
    // stays hovered (#646). Covering keeps the screen's widget state.
    let screen: Element<'a, Message> = if app.switcher.open || !open_modals(local, app).is_empty() {
        crate::widgets::covered::covered(screen.into())
    } else {
        screen.into()
    };
    let screen: Element<'a, Message> = match call::pip::model(app, &local.call) {
        Some(pip) => call::pip::over(
            screen,
            &pip,
            local.call.pip_menu,
            &local.media.frames,
            media::name_images(app, &local.media),
            Message::Pip,
        ),
        // `pip::over` is two layers: the window's and its menu's (#552).
        None => alone(alone(screen)),
    };
    // A streaming participant's hover card, beside its row.
    let screen = stream_hover::over(screen, &local.stream_hover, app, Message::StreamHover);
    // A stream tile's spectators, under their pill's slot (Daily use 38).
    let screen = call::spectators::over(screen, &local.spectators, app, |message| {
        Message::Call(call::Message::Spectators(message))
    });
    // A video tile's stream details, under its info mark (#1166).
    let screen =
        call::stream_details::over(screen, &local.stream_details, app, Message::StreamDetails);
    // A voice participant's menu. Always a stack with `screen` first, open or not: the menu
    // opening or closing then leaves the screen's widget state alone (the channel list
    // keeps its scroll position, #647), as `context_menu::view` stacks it.
    let screen: Element<'a, Message> = match &local.participant_menu {
        Some(state) => {
            let menu = participant_menu::model_on(
                app,
                state.user_id,
                state.connection_id.as_deref(),
                state.surface,
            );
            participant_menu::view(screen, &menu, state)
        }
        None => alone(screen),
    };
    // The channel, category and guild menus and their copy toasts (Daily use 29), the user
    // and DM menus and the "Change friend nickname" modal (Daily use 31).
    // The members page's sort, filter and page-size menus and its date range modal, under
    // the member menu its rows open (Server administration 28).
    let screen = members_page::over(screen, app, &local.account.members_page);
    let screen = menus::over(
        screen,
        &local.account.menus,
        app,
        local.account.messages.now_unix,
    );
    // The guild rail's add button menu (Daily use 34b).
    let screen = modals::add_guild::menu_over(screen, &local.account.add_guild, Message::AddGuild);
    // The status popout above the user area (Daily use 32).
    let screen = match status_popout::model(app, &local.account.status) {
        Some(popout) => status_popout::over(
            screen,
            &popout,
            &local.account.status,
            &local.media,
            status_popout::endpoints(app),
            Message::StatusPopout,
        ),
        None => alone(screen),
    };
    // The own activity line's menu above it (Game activity spec §9.3).
    let screen = status_popout::activity_menu_over(
        screen,
        app,
        &local.account.status,
        Message::StatusPopout,
    );
    // The expression picker, above the composer's buttons (Text chat 27); in its pick-one
    // mode it is over the custom status modal instead, see below. A stack either way, as
    // `expressions::over` (#1515).
    let screen = if local.expressions.pick_one() {
        alone(screen)
    } else {
        expressions::over(
            screen,
            app,
            &local.expressions,
            &local.media,
            Message::Expressions,
        )
    };
    // The composer's plus menu, above its button.
    let screen = match app.ui.selected_channel {
        Some(channel) => composer::with_plus_menu(
            screen,
            app,
            &local.account.messages.composer,
            &composer::model(app, channel, &composer::options(app, channel)),
            |message| Message::Messages(messages::Message::Composer(message)),
        ),
        None => alone(screen),
    };
    let screen = match local.stream_menu.as_ref().and_then(|state| {
        Some((
            state,
            stream_menu::model_in_call(app, &state.key, &local.call)?,
        ))
    }) {
        Some((state, menu)) => stream_menu::view(screen, &menu, state),
        None => alone(screen),
    };
    // The source picker while the store picks, under the menu its gear opens.
    let screen = match screenshare::picker::model(app, &local.screenshare.picker) {
        Some(picker) => {
            screenshare::picker::over(screen, picker, &local.screenshare, Message::ScreenShare)
        }
        None => alone(screen),
    };
    let screen = match (
        &local.screenshare.menu,
        screenshare::menu(app, &local.screenshare),
    ) {
        (Some(state), Some(menu)) => screenshare::view(screen, &menu, state, Message::ScreenShare),
        _ => alone(screen),
    };
    // The camera menu of the call bar's caret or the voice panel's button (Camera plan,
    // Task 14).
    let screen = camera_menu_over(screen, local, app);
    // The call bar's "More options" menu (#935).
    let screen = more_options_over(screen, local, app);
    // The soundboard, when the voice panel's button opened it.
    let screen = with_panel_soundboard(screen, local, app);
    // The header's popouts (Text chat 30), under the channel's header: left of the thread
    // panel while it is open (#779).
    let beside = if panel_open {
        f32::from(
            local
                .account
                .threads
                .panel
                .width
                .clamp(threads::panel::WIDTH_MIN, threads::panel::WIDTH_MAX),
        ) + spaces.thread
    } else {
        0.0
    };
    let screen = header_popouts(screen, model, local, app, beside, spaces);
    // The thread browser, the members popout, the thread menu, the settings modal and the
    // thread confirms (Text chat 44).
    let screen = threads::full_view::over(
        screen,
        app,
        &local.account.threads,
        &local.media,
        local.account.messages.now_unix,
        spaces,
        Message::Threads,
    );
    // The forum's "Sort & view" popout, post menu, "Edit tags" modal and toast.
    let screen = forum::over(
        screen,
        app,
        &local.account.forum,
        local.account.messages.now_unix,
        Some(&local.media),
        Message::Forum,
    );
    // The DM modals: "Select friends" while the store has it open, the group settings
    // while they are edited.
    let screen = match dms::friend_picker::model(app, &local.account.dms.query) {
        Some(picker) => dms::over(
            screen,
            dms::friend_picker::view(&picker, &local.media)
                .map(|message| Message::Dms(dms::Message::Picker(message))),
            Message::Dms(dms::Message::Picker(dms::friend_picker::Message::Cancel)),
        ),
        None => alone(screen),
    };
    let screen = match &local.account.dms.settings {
        Some(form) => dms::over(
            screen,
            dms::group_settings::view(
                &dms::group_settings::model(app, form),
                &local.media,
                local.account.dms.icon_picture(app),
            )
            .map(|message| Message::Dms(dms::Message::Settings(message))),
            Message::Dms(dms::Message::Settings(dms::group_settings::Message::Cancel)),
        ),
        None => alone(screen),
    };
    // "Crop group icon" over the group settings (Daily use 37a).
    let screen = match local
        .account
        .dms
        .settings
        .as_ref()
        .and_then(|form| form.crop.as_ref())
    {
        Some(crop) => crate::widgets::modal::over(
            screen,
            dms::group_settings::crop_view(crop)
                .map(|message| Message::Dms(dms::Message::Settings(message))),
            Message::Dms(dms::Message::Settings(
                dms::group_settings::Message::CropCancel,
            )),
        ),
        None => alone(screen),
    };
    // The notes entry's menu and the purge confirm (Text chat 43).
    let screen = dms::notes::overlay(screen, &local.account.dms.notes, |message| {
        Message::Dms(dms::Message::Notes(message))
    });
    // The reactors modal (Text chat 24), opened from a reaction's tooltip.
    let screen = match modals::reactors::model(app)
        .filter(|_| local.account.messages.reactors_open())
    {
        Some(reactors) => modals::reactors::over(screen, &reactors, app, &local.media, |event| {
            Message::Messages(messages::Message::Reactors(event))
        }),
        None => alone(screen),
    };
    // Who voted for the answers of a poll.
    let screen =
        match modals::poll_voters::model(app).filter(|_| local.account.messages.voters_open()) {
            Some(voters) => modals::poll_voters::over(screen, &voters, &local.media, |event| {
                Message::Messages(messages::Message::PollVoters(event))
            }),
            None => alone(screen),
        };
    // The upload tray's "Edit attachment" and the alert about refused files (Text chat 26).
    let screen = match attachment_form(local) {
        Some((at, form)) => modals::attachment_edit::over(screen, form, move |event| {
            at.message(composer::Message::EditModal(event))
        }),
        None => alone(screen),
    };
    // The plus menu's "Create poll" can belong to either composer, including the thread
    // side panel (`CreatePollModal` is available in threads).
    let poll_form = local
        .account
        .messages
        .composer
        .poll_form()
        .map(|(channel, form)| (channel, form, false))
        .or_else(|| {
            local
                .account
                .threads
                .panel
                .chat
                .composer
                .poll_form()
                .map(|(channel, form)| (channel, form, true))
        });
    let screen = match poll_form {
        Some((channel, form, thread_panel)) => modals::poll_create::over(
            screen,
            &modals::poll_create::model(app, channel, form),
            move |event| {
                let message = composer::Message::PollModal(event);
                if thread_panel {
                    Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
                        messages::Message::Composer(message),
                    )))
                } else {
                    Message::Messages(messages::Message::Composer(message))
                }
            },
        ),
        None => alone(screen),
    };
    // Why a voice join was refused, and a refused moderation action (Daily use 36).
    let screen = match modals::voice_refusal::model(app) {
        Some(alert) => modals::voice_refusal::over(
            screen,
            &alert,
            Message::VoiceRefusal(modals::voice_refusal::Message::Close),
        ),
        None => alone(screen),
    };
    let screen = participant_menu::failure_over(screen, app);
    // A developer-mode "Debug …" dialog (#1243).
    let screen = match modals::record_debug::model(app) {
        Some(dialog) => modals::record_debug::over(
            screen,
            &dialog,
            Message::RecordDebug(modals::record_debug::Message::Close),
        ),
        None => alone(screen),
    };
    // "Voice connection confirmation": the user is in the channel on another device (#1539).
    let screen = match modals::voice_connection_confirm::model(app) {
        Some(confirm) => modals::voice_connection_confirm::over(
            screen,
            &confirm,
            Message::VoiceConnectionConfirm,
        ),
        None => alone(screen),
    };
    // "Join this voice channel?" (Settings plan Task 20).
    let screen = match local.account.voice_join_confirm {
        Some(_) => message_actions::confirm::over(
            screen,
            &message_actions::confirm::join_voice(),
            None,
            Message::JoinVoiceConfirm,
        ),
        None => alone(screen),
    };
    // "Camera preview" and the camera's notice modal (Camera plan, Task 14).
    let screen = camera_over(screen, local, app);
    let screen = match modals::upload_errors::model(app) {
        Some(alert) => modals::upload_errors::over(screen, &alert, |event| {
            Message::Messages(messages::Message::Composer(composer::Message::Refusal(
                event,
            )))
        }),
        None => alone(screen),
    };
    // Files dragged over the window.
    let screen = match drop_target(app, local).and_then(|channel| {
        modals::drop_overlay::model(app, channel, &local.account.messages.composer.drop)
    }) {
        Some(drop) => modals::drop_overlay::over(screen, &drop),
        None => alone(screen),
    };
    // The friend row's "More" menu.
    let screen = friends::over(screen, app, &local.account.friends, Message::Friends);
    // "Report message" (Daily use 39), under the message actions' confirms: its "Block"
    // asks through the generic confirm over it.
    let screen = report_over(screen, local, app);
    // A guild's "Notification settings" (Daily use 30).
    let screen = match modals::notification_settings::model(app, local) {
        Some(settings) => modals::notification_settings::over(
            screen,
            app,
            &settings,
            media::name_images(app, &local.media).as_ref(),
            Message::NotificationSettings,
        ),
        None => alone(screen),
    };
    // "Edit community profile" (member cosmetics plan Task 30).
    let screen = modals::community_profile::over(
        screen,
        app,
        &local.account.community_profile,
        &local.media,
        &local.fonts,
        // "Your banner"'s buttons take keys while the sheet is the top layer (#1567).
        !app.switcher.open && open_modals(local, app).last() == Some(&Modal::CommunityProfile),
        Message::CommunityProfile,
    );
    // The invite modal of a channel and "Create or join a community" (Daily use 34b).
    let screen = match modals::invite::model(app, &local.account.invite) {
        Some(invite) => modals::invite::over(
            screen,
            &invite,
            &local.account.invite,
            app,
            &local.media,
            Message::Invite,
        ),
        None => alone(screen),
    };
    // The voice message modal, then its error modal (voice messages spec §5.2).
    let screen = match flaxative_core::selectors::voice_note::voice_modal(app) {
        Some(model) => {
            let playhead = local
                .account
                .voice_note
                .playhead(&model, std::time::Instant::now());
            voice_note::over(screen, &model, playhead, Message::VoiceNote)
        }
        None => screen,
    };
    let screen = match flaxative_core::selectors::voice_note::voice_failure(app) {
        Some(failure) => voice_note::failure_over(
            screen,
            failure,
            Message::VoiceNote(voice_note::Message::DismissFailure),
        ),
        None => screen,
    };
    let screen = match modals::add_guild::model(app) {
        Some(add_guild) => modals::add_guild::over(
            screen,
            &add_guild,
            &local.account.add_guild,
            app,
            Message::AddGuild,
        ),
        None => alone(screen),
    };
    // "Create channel" and "Create category" (#663).
    let screen = match modals::channel_create::model(app) {
        Some(create) => {
            modals::channel_create::over(screen, app, &local.media, &create, Message::ChannelCreate)
        }
        None => alone(screen),
    };
    // "Duplicate channel" (Server administration 29).
    let screen = match modals::duplicate_channel::model(app) {
        Some(duplicate) => modals::duplicate_channel::over(
            screen,
            &duplicate,
            &local.account.duplicate_channel,
            Message::DuplicateChannel,
        ),
        None => alone(screen),
    };
    // "Leave group" and "Leave community" with their switch (Daily use 33).
    let screen = match modals::leave::model(app, &local.account.leave) {
        Some(leave) => modals::leave::over(screen, &leave, Message::Leave),
        None => alone(screen),
    };
    // "Start voice call?" of "Confirm before starting calls" (Settings plan Task 19).
    let screen = calls::start_confirm_over(screen, local.account.call_confirm, Message::Calls);
    // The custom status modal and the emoji picker it opens (Daily use 32).
    let screen = match &local.account.status.custom_status {
        Some(form) => modals::custom_status::over(
            screen,
            &modals::custom_status::model(app, form),
            status_popout::images(&local.media, status_popout::endpoints(app)),
            Message::CustomStatus,
        ),
        None => alone(screen),
    };
    let screen = if local.expressions.pick_one() {
        expressions::over(
            screen,
            app,
            &local.expressions,
            &local.media,
            Message::Expressions,
        )
    } else {
        stack![screen].into()
    };
    // The updater's modals (Text chat 73).
    let screen = match modals::update::model(app) {
        Some(modal) => modals::update::over(screen, &modal, Message::Update),
        None => alone(screen),
    };
    // The follow modal and a copy's community card (Text chat 48).
    let screen = announcements_over(screen, local, app);
    // The full profile (Daily use 38) is over every other modal: it is opened from popouts,
    // menus, rows and other modals, which it replaces or covers. Over it are the popout (one
    // opened from the modal shows on top), the lightbox, the message confirms and the
    // external-link warning its bio, badges and connections ask for.
    let screen = match flaxative_core::selectors::profile::profile_modal(app) {
        Some(modal) => profile_modal::over(
            screen,
            &modal,
            &local.account.profile_modal,
            app,
            &local.media,
            Message::ProfileModal,
        ),
        None => alone(screen),
    };
    let screen = match flaxative_core::selectors::profile::popout(app) {
        Some(popout) => profile_popout::over(
            screen,
            &popout,
            app,
            &local.media,
            local.account.profile_modal.bio_revealed(popout.user_id),
            Message::Profile,
            move |user_id, bounds| Message::OpenProfile {
                user_id,
                guild_id: app.ui.selected_guild,
                bounds,
            },
        ),
        None => alone(screen),
    };
    // A tag card (#1530) is opened from chips in rows, the profile popout and the full
    // profile: over both.
    let screen = tag_card_over(screen, local, app);
    // The roles menu of the profile's "Add role" (#217): over the popout and the modal.
    let screen = menus::over_profile(screen, &local.account.menus, app);
    // The lightbox is over every layer of the screen (#610: `media_viewer::over` covers
    // them, so none floats over it or takes the pointer); only what its own toolbar opens
    // goes over it: the message confirms ("Delete attachment"), the forward modal and "Add
    // to saved media" (Daily use 37a).
    let screen = match media_viewer::model(app, media_viewer::channel_policy(app)) {
        Some(viewer) => media_viewer::over(
            screen,
            &viewer,
            &local.media.viewer,
            Some(&local.media.images),
            local.media.elapsed,
            Some(crate::widgets::video_player::Videos {
                app,
                frames: &local.media.frames,
                players: &local.media.videos,
                message_id: viewer.message_id,
            }),
            Message::MediaViewer,
        ),
        None => alone(screen),
    };
    // The media menu opened on the lightbox's picture (#1211).
    let screen = menus::over_lightbox(screen, &local.account.menus, app);
    let screen = message_actions_over(screen, local, app);
    // "Add to saved media", from an attachment's star or the lightbox's.
    let screen = match &local.account.saved_media {
        Some(form) => modals::add_saved_media::over(screen, form, Message::SavedMedia),
        None => alone(screen),
    };
    // A toast while the lightbox is open, over it (#638).
    let screen = menus::toast_over_lightbox(
        screen,
        &local.account.menus,
        app,
        local.account.messages.now_unix,
    );
    // A video in fullscreen fills the window over everything else (Text chat 67).
    let screen = if crate::widgets::video_player::fullscreen(app).is_some() {
        let layer = iced::widget::responsive(move |size| {
            crate::widgets::video_player::fullscreen_layer(
                app,
                &local.media.frames,
                &local.media.videos,
                size,
            )
            .unwrap_or_else(|| iced::widget::space().into())
            .map(Message::Video)
        });
        iced::widget::stack![screen, layer].into()
    } else {
        alone(screen)
    };
    // The invite accept modal (Daily use 34a), under the external-link warning.
    let screen = match modals::invite_accept::model(app) {
        Some(model) => modals::invite_accept::over(
            screen,
            &model,
            crate::widgets::message_content::invite::Pictures::of(app, Some(&local.media)),
            Message::InviteAccept,
        ),
        None => alone(screen),
    };
    // The quick switcher (Daily use 35).
    let screen = quick_switcher::over(screen, app, &local.media, Message::QuickSwitcher);
    // The external-link warning (Text chat 43) is over everything: any link can ask for it.
    match modals::external_link::model(app, &local.links) {
        Some(warning) => modals::external_link::over(screen, &warning, Message::ExternalLink),
        None => alone(screen),
    }
}

/// The message context menu, the forward modal and the message confirms (Text chat 29)
/// over `screen`.
fn message_actions_over<'a>(
    screen: Element<'a, Message>,
    local: &'a Local,
    app: &'a App,
) -> Element<'a, Message> {
    use message_actions::{Message as Actions, confirm, forward, menu};

    let actions = &local.account.messages.actions;
    let wrap = |message| Message::Messages(messages::Message::Actions(message));
    let screen = match &actions.menu {
        Some(state) => menu::over(
            screen,
            app,
            state,
            messages::emoji_images(app, Some(&local.media)),
            wrap,
        ),
        None => menu::closed(screen),
    };
    let screen = match &actions.forward {
        Some(state) => forward::over(
            screen,
            app,
            state,
            media::name_images(app, &local.media).as_ref(),
            move |message| wrap(Actions::Forward(message)),
        ),
        None => alone(screen),
    };
    // Over "Transfer community ownership" the store's alert is that modal's to draw, on top
    // of it (`modals::transfer_ownership::over`).
    match confirm::model(app, actions).filter(|_| modals::transfer_ownership::model(app).is_none())
    {
        Some(model) => {
            let preview = model.message.and_then(|(channel_id, message_id)| {
                messages::preview(
                    app,
                    &local.account.messages,
                    Some(&local.media),
                    channel_id,
                    message_id,
                )
                .map(|row| row.map(|_| confirm::Message::Preview))
            });
            confirm::over(screen, &model, preview, move |message| {
                wrap(Actions::Confirm(message))
            })
        }
        None => alone(screen),
    }
}

/// The report flow modal over `screen` while a report is open, with the reported message
/// drawn as in the list.
fn report_over<'a>(
    screen: Element<'a, Message>,
    local: &'a Local,
    app: &'a App,
) -> Element<'a, Message> {
    let Some(model) = modals::report::model(app) else {
        return alone(screen);
    };
    let preview = modals::report::target(app)
        .filter(|_| modals::report::shows_preview(&model))
        .and_then(|(channel_id, message_id)| {
            messages::preview(
                app,
                &local.account.messages,
                Some(&local.media),
                channel_id,
                message_id,
            )
        })
        .map(|row| row.map(|_| modals::report::Message::Preview));
    modals::report::over(screen, &model, preview, Message::Report)
}

/// The "Follow this channel" modal and the community card of a crossposted copy over
/// `screen`, while they are open.
fn announcements_over<'a>(
    screen: Element<'a, Message>,
    local: &'a Local,
    app: &'a App,
) -> Element<'a, Message> {
    let state = &local.account.messages.announcements;
    let screen = match &state.follow {
        Some(follow) => announcements::follow::over(
            screen,
            &announcements::follow::model(app, follow),
            |message| Message::Announcements(announcements::Message::Follow(message)),
        ),
        None => alone(screen),
    };
    match &state.card {
        Some(card) => announcements::crosspost_card::over(screen, app, card, |message| {
            Message::Announcements(announcements::Message::Card(message))
        }),
        None => alone(screen),
    }
}

/// The tag card of a chip over `screen`, while it is open (community tags, #1530).
fn tag_card_over<'a>(
    screen: Element<'a, Message>,
    local: &'a Local,
    app: &'a App,
) -> Element<'a, Message> {
    let Some(state) = &local.account.tag_card else {
        return alone(screen);
    };
    let endpoints = status_popout::endpoints(app);
    let images = endpoints.map(|endpoints| crate::widgets::emoji::EmojiImages {
        images: &local.media.images,
        endpoints,
        elapsed: std::time::Duration::ZERO,
    });
    tag_card::over(screen, app, state, images.as_ref(), Message::TagCard)
}

/// Follow a new guild voice target once, after the store accepts a join. Never
/// redirect another guild, a DM, or a later navigation within the same call.
pub fn joined_voice_chat(
    local: &mut Local,
    app: &App,
    previous: Option<Snowflake>,
) -> Option<UserAction> {
    let id = call::pip::call_channel(app)?;
    if Some(id) == previous {
        return None;
    }
    let guild = app.voice.connection.target()?.guild_id?;
    let channel = app.channels.by_id.get(&id)?;
    if app.ui.selected_guild != Some(guild)
        || channel.guild_id != Some(guild)
        || channel.r#type != fluxer_proto::ChannelType::GuildVoice
        || !flaxative_core::selectors::sidebar::can_view(app, channel)
    {
        return None;
    }
    local.account.voice_chat_preview = None;
    local.call.server_voice_chat_open = true;
    (app.ui.selected_channel != Some(id)).then_some(UserAction::SelectChannel(id))
}

/// Ordinary navigation or hiding chat closes only the disconnected preview, not an
/// active call's chat state. Explicit Join keeps the open sidebar while changing mode.
fn close_voice_chat_preview(local: &mut Local) {
    if local.account.voice_chat_preview.take().is_some() {
        local.call.server_voice_chat_open = false;
    }
}

/// Open only a shortcut still present in this account and accessible now.
fn voice_channel_action(
    local: &mut Local,
    app: &App,
    channel_id: Snowflake,
    action: VoiceChannelAction,
) -> Vec<UserAction> {
    let Some(channel) = app.channels.by_id.get(&channel_id).filter(|channel| {
        channel.r#type == fluxer_proto::ChannelType::GuildVoice
            && flaxative_core::selectors::sidebar::can_view(app, channel)
    }) else {
        return Vec::new();
    };
    let Some(guild) = channel
        .guild_id
        .filter(|guild| app.guilds.by_id.contains_key(guild))
    else {
        return Vec::new();
    };
    match action {
        VoiceChannelAction::OpenChat => {
            local.account.voice_join_confirm = None;
            local.call.server_voice_chat_open = true;
            local.account.voice_chat_preview =
                (!call::in_channel(app, channel_id)).then_some(channel_id);
            let mut actions = Vec::new();
            if app.ui.selected_guild != Some(guild) {
                actions.push(UserAction::SelectGuild(Some(guild)));
            }
            // SelectChannel loads only the text history. Never JoinVoice or open microphone/transport.
            actions.push(UserAction::SelectChannel(channel_id));
            actions
        }
        VoiceChannelAction::Invite if flaxative_core::invites::can_invite(app, channel_id) => {
            let actions = vec![UserAction::Invite(
                flaxative_core::event::InviteAction::Create { channel_id },
            )];
            modals::invite::open_on(&mut local.account.invite, &actions);
            actions
        }
        VoiceChannelAction::Edit if flaxative_core::menus::can_edit_channel(app, channel_id) => {
            vec![UserAction::Admin(
                flaxative_core::AdminAction::OpenChannelSettings {
                    channel_id,
                    tab: None,
                },
            )]
        }
        _ => Vec::new(),
    }
}

fn favorite_navigation(app: &App, channel_id: Snowflake) -> Vec<UserAction> {
    let Some(channel) = app.user_settings.queue.prefs().and_then(|prefs| {
        prefs.favorites.channels.iter().find_map(|favorite| {
            (favorite.channel_id == channel_id.to_string())
                .then(|| flaxative_core::settings::favorite_channel(app, &favorite.channel_id, &favorite.guild_id))
                .flatten()
        })
    }) else {
        return Vec::new();
    };
    let mut actions = Vec::new();
    if channel.guild_id != app.ui.selected_guild {
        actions.push(UserAction::SelectGuild(channel.guild_id));
    }
    actions.push(UserAction::SelectChannel(channel.id));
    actions
}

/// The existing account-scoped synced-preferences operation used by Favorites category UI.
fn delete_favorite_category_action(category_id: String) -> UserAction {
    UserAction::Settings(flaxative_core::settings::SettingsAction::EditFavoriteCategory(
        fluxer_proto::prefs::FavoriteCategoryEdit::Delete { category_id },
    ))
}

fn favorite_category_reorder_action(
    favorites: &fluxer_proto::prefs::FavoritesState,
    category_id: String,
    before_category_id: Option<String>,
) -> Option<UserAction> {
    (favorites.categories.iter().any(|category| category.id == category_id)
        && before_category_id.as_ref().is_none_or(|before| {
            before != &category_id
                && favorites.categories.iter().any(|category| &category.id == before)
        }))
        .then(|| {
            UserAction::Settings(
                flaxative_core::settings::SettingsAction::EditFavoriteCategory(
                    fluxer_proto::prefs::FavoriteCategoryEdit::Move {
                        category_id,
                        before_category_id,
                    },
                ),
            )
        })
}

fn favorite_channel_reorder_action(
    favorites: &fluxer_proto::prefs::FavoritesState,
    edit: fluxer_proto::prefs::FavoriteChannelReorderEdit,
) -> Option<UserAction> {
    let channel_exists = favorites.channels.iter().any(|channel| {
        channel.channel_id == edit.channel_id && channel.guild_id == edit.guild_id
    });
    let category_exists = edit.category_id.as_ref().is_none_or(|category_id| {
        favorites.categories.iter().any(|category| &category.id == category_id)
    });
    let anchor_matches = edit.before_channel_id.as_ref().is_none_or(|before_id| {
        before_id != &edit.channel_id && favorites.channels.iter().any(|channel| {
            &channel.channel_id == before_id
                && channel.parent_id.as_deref() == edit.category_id.as_deref()
        })
    });
    (channel_exists && category_exists && anchor_matches).then(|| {
        UserAction::Settings(flaxative_core::settings::SettingsAction::ReorderFavoriteChannel(
            edit,
        ))
    })
}

#[cfg(test)]
mod favorite_category_tests {
    use super::delete_favorite_category_action;
    use flaxative_core::UserAction;
    use fluxer_proto::prefs::{
        FavoriteCategory, FavoriteCategoryEdit, FavoriteChannel, FavoritesState,
    };

    #[test]
    fn deleting_favorite_category_ungroups_but_keeps_its_channels() {
        let action = delete_favorite_category_action("work".to_owned());
        let UserAction::Settings(
            flaxative_core::settings::SettingsAction::EditFavoriteCategory(edit),
        ) = action
        else {
            panic!("category delete should use the synced category edit");
        };
        assert_eq!(
            edit,
            FavoriteCategoryEdit::Delete {
                category_id: "work".to_owned()
            }
        );

        let mut favorites = FavoritesState {
            categories: vec![FavoriteCategory {
                id: "work".to_owned(),
                name: "Work".to_owned(),
                position: 0,
                ..FavoriteCategory::default()
            }],
            channels: vec![FavoriteChannel {
                channel_id: "channel".to_owned(),
                guild_id: "guild".to_owned(),
                parent_id: Some("work".to_owned()),
                ..FavoriteChannel::default()
            }],
            collapsed_category_ids: vec!["work".to_owned()],
            ..FavoritesState::default()
        };
        assert!(favorites.apply_category(&edit));
        assert!(favorites.categories.is_empty());
        assert!(favorites.collapsed_category_ids.is_empty());
        assert_eq!(favorites.channels.len(), 1);
        assert_eq!(favorites.channels[0].parent_id, None);
    }
}

#[cfg(test)]
mod favorite_reorder_route_tests {
    use super::{favorite_category_reorder_action, favorite_channel_reorder_action};
    use flaxative_core::{UserAction, settings::SettingsAction};
    use fluxer_proto::prefs::{
        FavoriteCategory, FavoriteCategoryEdit, FavoriteChannel, FavoriteChannelReorderEdit,
        FavoritesState,
    };

    fn favorites() -> FavoritesState {
        FavoritesState {
            categories: vec![
                FavoriteCategory {
                    id: "work".into(),
                    position: 0,
                    ..FavoriteCategory::default()
                },
                FavoriteCategory {
                    id: "home".into(),
                    position: 1,
                    ..FavoriteCategory::default()
                },
            ],
            channels: vec![
                FavoriteChannel {
                    channel_id: "channel-a".into(),
                    guild_id: "guild-a".into(),
                    ..FavoriteChannel::default()
                },
                FavoriteChannel {
                    channel_id: "channel-b".into(),
                    guild_id: "guild-b".into(),
                    parent_id: Some("work".into()),
                    ..FavoriteChannel::default()
                },
            ],
            ..FavoritesState::default()
        }
    }

    #[test]
    fn category_drop_routes_to_existing_synced_category_move() {
        let action = favorite_category_reorder_action(
            &favorites(),
            "work".into(),
            Some("home".into()),
        )
        .expect("valid category drag should route");
        let UserAction::Settings(SettingsAction::EditFavoriteCategory(edit)) = action else {
            panic!("category drag should use the synced category edit");
        };
        assert_eq!(
            edit,
            FavoriteCategoryEdit::Move {
                category_id: "work".into(),
                before_category_id: Some("home".into()),
            }
        );
        assert!(favorite_category_reorder_action(&favorites(), "missing".into(), None).is_none());
    }

    #[test]
    fn channel_drop_routes_only_when_source_and_anchor_still_match() {
        let edit = FavoriteChannelReorderEdit {
            channel_id: "channel-a".into(),
            guild_id: "guild-a".into(),
            category_id: Some("work".into()),
            before_channel_id: Some("channel-b".into()),
        };
        let action = favorite_channel_reorder_action(&favorites(), edit.clone())
            .expect("valid channel drag should route");
        let UserAction::Settings(SettingsAction::ReorderFavoriteChannel(actual)) = action else {
            panic!("channel drag should use the account settings queue");
        };
        assert_eq!(actual, edit);
        assert!(favorite_channel_reorder_action(
            &favorites(),
            FavoriteChannelReorderEdit {
                before_channel_id: Some("removed".into()),
                ..edit
            }
        )
        .is_none());
    }
}

/// What the header shows of search, pins and the inbox: pins in text channels (not in voice
/// channels; a DM's pins button is one of its DM buttons, Text chat 32), the search bar and
/// the inbox while a channel is open.
fn header_tools<'q>(model: &MainModel, app: &'q App) -> header::Tools<'q> {
    let open = model.header.channel_name.is_some();
    let dm = dms::header_model(app).is_some();
    // A forum's header has no pins (`showPins={false}`).
    let forum = forum::selected_forum(app).is_some();
    header::Tools {
        pins: (open
            && !dm
            && !forum
            && !model.header.icon.is_some_and(crate::theme::icons::is_voice))
        .then_some(app.chat.pins.open.is_some()),
        search: open.then_some(app.chat.search.text.as_str()),
        search_scope: None,
        inbox_open: app.chat.inbox.open.is_some(),
        notification_settings: modals::notification_settings::header_guild(app),
        follow: app
            .ui
            .selected_channel
            .filter(|channel| open && announcements::follow::shows_button(app, *channel)),
        thread_browser: threads::selected_browser_parent(app).map(|parent| {
            (
                parent,
                app.chat
                    .thread_admin
                    .browser
                    .as_ref()
                    .is_some_and(|browser| browser.parent == parent),
            )
        }),
        keyboard_hints: !flaxative_core::selectors::settings_pages::accessibility(app)
            .hide_keyboard_hints,
        thread_panel: None,
        compact: false,
    }
}

/// What the result, pin and inbox cards need to draw their messages.
fn card_ctx<'a>(local: &'a Local, app: &'a App) -> search::results::CardCtx<'a> {
    search::results::CardCtx {
        app,
        media: Some(&local.media),
        utc_offset: app.utc_offset(),
        now_unix: local.account.messages.now_unix,
        views: Some((&local.account.messages, &local.account.threads.panel.chat)),
    }
}

/// `message` of the message view that shows `channel_id`: the thread side panel's when the
/// channel is the thread open there (and not the selected channel), else the selected
/// channel's.
fn in_message_view(app: &App, channel_id: Snowflake, message: messages::Message) -> Message {
    if app.chat.threads.open_panel == Some(channel_id)
        && app.ui.selected_channel != Some(channel_id)
    {
        Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            message,
        )))
    } else {
        Message::Messages(message)
    }
}

/// The header's padding and the gap between its tools (`--channel-header-padding-inline`,
/// `--channel-header-gap`), and a tool button's width: where each tool's right edge is.
const HEADER_EDGE: f32 = 16.0;
const HEADER_TOOL: f32 = 32.0;
/// The popouts' distance from what opens them (`offsetMainAxis`).
const POPOUT_OFFSET: f32 = 8.0;

/// `screen` with the search suggestions, the pins popout or the inbox popout open under the
/// header, each right-aligned with what opened it (`position="bottom-end"`) and shrunk to the
/// window; a click elsewhere closes it. `beside` is the width of what is right of the
/// header (the thread panel), which the tools' places are counted from (#779).
fn header_popouts<'a>(
    screen: Element<'a, Message>,
    model: &MainModel,
    local: &'a Local,
    app: &'a App,
    beside: f32,
    spaces: Spaces,
) -> Element<'a, Message> {
    let top = spaces.over_content() + DARK.layout.header_height + POPOUT_OFFSET;
    let edge = spaces.after_content() + beside + HEADER_EDGE;
    // From the right: the inbox button, the update button while there is one, the search
    // bar, the member list toggle, the pins.
    // Under the client's title bar (#1500) the update and inbox buttons are the bar's: the
    // inbox opens under the bar's button, the search bar ends the header.
    let in_bar = crate::widgets::title_bar::bar_drawn();
    let has_update = flaxative_core::selectors::update_button(app).is_some();
    let (inbox_top, inbox_right) = if in_bar {
        (POPOUT_OFFSET, crate::widgets::title_bar::inbox_right())
    } else {
        (top, edge)
    };
    // The same width query and spacing as the actual channel header. Keep the ordinary
    // and thread-panel variants aligned even when the available viewport is narrow.
    let around = spaces.outer.left
        + spaces.outer.right
        + spaces.rail_beside()
        + spaces.lists
        + f32::from(model.sidebar.width.clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX));
    let metrics = move |window: f32| {
        let width = window - around - beside;
        let panel = (beside > 0.0).then(|| header::panel_header(width));
        let compact = panel.is_none() && header::compact(width);
        let gap = header::toolbar_gap(compact);
        let search_width = header::laid_out_search_width(panel, compact);
        let search_right = if in_bar {
            edge
        } else {
            inbox_right + (HEADER_TOOL + gap) * if has_update { 2.0 } else { 1.0 }
        };
        (search_right, search_width, gap)
    };
    let has_members = model.header.has_members;
    let pins_right = move |window: f32| {
        let (search_right, search_width, gap) = metrics(window);
        let members = if has_members { HEADER_TOOL + gap } else { 0.0 };
        search_right + search_width + gap + members
    };
    // `content` right-aligned `right` from the window's edge, under the header. A click on
    // it stays in it: the backdrop under it closes the popout only for a click elsewhere
    // (#848).
    let at_top =
        move |content: Element<'a, Message>, right: f32, top: f32| -> Element<'a, Message> {
            container(iced::widget::opaque(content))
                .width(Fill)
                .height(Fill)
                .align_right(Fill)
                .padding(Padding {
                    top,
                    right,
                    ..Padding::ZERO
                })
                .into()
        };
    let at = move |content: Element<'a, Message>, right: f32| at_top(content, right, top);
    let popout = if let Some(pins) = pins::model(app) {
        let ctx = card_ctx(local, app);
        let wanted = popout_resize::size(&local.popouts, app, Popout::Pins);
        let popout = iced::widget::responsive(move |size| {
            let pins_right = pins_right(size.width);
            let width = wanted.width.min(size.width - pins_right - HEADER_EDGE);
            let height = wanted.height.min(size.height - top - HEADER_EDGE);
            let card = pins::view(&pins, ctx, (width, height)).map(Message::Pins);
            at(
                popout_resize::with_handles(
                    card,
                    Popout::Pins,
                    iced::Size::new(width, height),
                    Message::PopoutResize,
                ),
                pins_right,
            )
        });
        Some((popout.into(), Message::Pins(pins::Message::Close)))
    } else if let Some(inbox) = inbox::model(app) {
        let ctx = card_ctx(local, app);
        let wanted = popout_resize::size(&local.popouts, app, Popout::Inbox);
        let popout = iced::widget::responsive(move |size| {
            let width = wanted.width.min(size.width - inbox_right - HEADER_EDGE);
            let height = wanted.height.min(size.height - inbox_top - HEADER_EDGE);
            let card = inbox::view(&inbox, ctx, (width, height)).map(Message::Inbox);
            at_top(
                popout_resize::with_handles(
                    card,
                    Popout::Inbox,
                    iced::Size::new(width, height),
                    Message::PopoutResize,
                ),
                inbox_right,
                inbox_top,
            )
        });
        Some((popout.into(), Message::Inbox(inbox::Message::Close)))
    } else if local.account.search.menu == Some(search::Menu::BarScope)
        && model.header.channel_name.is_some()
    {
        // The scope menu opens under the bar, from its left edge (`openFromElementBottomRight`
        // of the glass, #395).
        let popout = iced::widget::responsive(move |size| {
            let (search_right, search_width, _) = metrics(size.width);
            let right = (search_right + search_width - search::results::MENU_WIDTH).max(0.0);
            at(
                search::results::bar_scope_menu(app).map(Message::Search),
                right,
            )
        });
        Some((popout.into(), Message::Search(search::Message::CloseMenu)))
    } else if local.account.search.suggesting && model.header.channel_name.is_some() {
        let sections = search::suggestions::model(app, &app.chat.search.text);
        (!sections.is_empty()).then(|| {
            let selected = local.account.search.selected;
            // ↑ and ↓ step through the rows wherever the focus is (#395).
            let popout = iced::widget::responsive(move |size| {
                let (search_right, _, _) = metrics(size.width);
                let content = crate::widgets::key_intercept::intercept(
                    search::suggestions::view(&sections, selected),
                    |key, modifiers| {
                        use iced::keyboard::{Key, key::Named};
                        if modifiers.command() || modifiers.alt() || modifiers.shift() {
                            return None;
                        }
                        match key {
                            Key::Named(Named::ArrowDown) => Some(search::Message::Step(true)),
                            Key::Named(Named::ArrowUp) => Some(search::Message::Step(false)),
                            _ => None,
                        }
                    },
                ).map(Message::Search);
                at(content, search_right)
            });
            (popout.into(), Message::Search(search::Message::Dismiss))
        })
    } else {
        None
    };
    // While an edge is dragged, the whole window follows the pointer (#395).
    let popout = popout.map(|(popout, on_close)| {
        match popout_resize::drag_layer(&local.popouts, Message::PopoutResize) {
            Some(layer) => (stack![popout, layer].into(), on_close),
            None => (popout, on_close),
        }
    });
    over(screen, popout)
}

/// `screen` with `popout` over it and a backdrop that sends its message on a click
/// elsewhere. Always a stack with `screen` first, open or not: a popout opening or closing
/// then leaves the screen's widget state alone (the search bar keeps its focus while its
/// suggestions open, #485). While it is open, the screen is covered: nothing of it floats
/// over the popout (#660); covering keeps its widget state too.
fn over<'a>(
    screen: Element<'a, Message>,
    popout: Option<(Element<'a, Message>, Message)>,
) -> Element<'a, Message> {
    match popout {
        Some((popout, on_close)) => stack![crate::widgets::covered::covered(screen)]
            .push(
                mouse_area(space().width(Fill).height(Fill))
                    .on_press(on_close.clone())
                    .on_right_press(on_close),
            )
            .push(popout)
            .into(),
        None => alone(screen),
    }
}

/// How far above the bottom the popout's bottom edge is in the full call view: the bar
/// floats 16 px over the edge, is 56 px high, and the popout keeps 8 px from it.
const SOUNDBOARD_ABOVE_BAR: f32 = 16.0 + 56.0 + 8.0;
/// In the compact view the bar is near its top: the popout opens under the compact view.
const SOUNDBOARD_BELOW_COMPACT: f32 = call::compact::HEIGHT + 8.0;

/// The call view with the soundboard popout over it while it is open: anchored to the
/// control bar, centred like it; a click anywhere else closes it.
fn with_soundboard<'a>(
    call: Element<'a, Message>,
    local: &'a Local,
    app: &'a App,
    compact: bool,
) -> Element<'a, Message> {
    // Opened from the voice panel, it opens above the panel's button instead.
    if !local.soundboard.open || local.soundboard.anchor.is_some() {
        return call;
    }
    let images = &local.media.images;
    let popout = soundboard::view(app, &local.soundboard, images, local.media.elapsed)
        .map(Message::Soundboard);
    let placed = if compact {
        container(popout)
            .center_x(Fill)
            .height(Fill)
            .padding(Padding {
                top: SOUNDBOARD_BELOW_COMPACT,
                ..Padding::ZERO
            })
    } else {
        container(popout)
            .center_x(Fill)
            .height(Fill)
            .align_bottom(Fill)
            .padding(Padding {
                bottom: SOUNDBOARD_ABOVE_BAR,
                ..Padding::ZERO
            })
    };
    let layers = stack![
        // Nothing of the call view (the hover bar of a message in its chat) floats over the
        // popout (#660).
        crate::widgets::covered::covered(call),
        mouse_area(space().width(Fill).height(Fill))
            .on_press(Message::Soundboard(soundboard::Message::Close)),
        placed,
    ];
    // Its dialogs are drawn over the whole window (`with_panel_soundboard`, or the
    // fullscreen call's layers), not in the call view, which can be narrower than they are
    // (#1574).
    layers.into()
}

/// The soundboard popout opened from the voice panel's button at `anchor`, above it
/// (`SoundboardPopoutTrigger anchor="sidebar" position="top-start"`, 8 px away); a click
/// anywhere else closes it. Drawn only while the panel shows the button.
///
/// Over it (or over the screen), the soundboard's dialog when one is open, whichever button
/// opened the popout: centred in the window as the original's modals, never in the call view,
/// which can be narrower than the dialog (#1574: the trimmer's waveform was cut off there and
/// the member list took the pointer over its end). The fullscreen call draws it itself.
fn with_panel_soundboard<'a>(
    screen: Element<'a, Message>,
    local: &'a Local,
    app: &'a App,
) -> Element<'a, Message> {
    // Two layers, the popout's and the dialog's, each a stack open or not (#552).
    let anchor = local
        .soundboard
        .anchor
        .filter(|_| local.soundboard.open)
        .filter(|_| {
            voice_panel::model(app)
                .and_then(|panel| panel.soundboard)
                .is_some()
        });
    let opened = match anchor {
        Some(anchor) => {
            let card = soundboard::view(
                app,
                &local.soundboard,
                &local.media.images,
                local.media.elapsed,
            )
            .map(Message::Soundboard);
            popout::view_at(
                screen,
                card,
                anchor,
                popout::Placement::TopStart,
                Message::Soundboard(soundboard::Message::Close),
            )
        }
        None => alone(screen),
    };
    with_soundboard_dialog(opened, local, app)
}

/// `layers` with the soundboard's dialog (upload, edit, delete) over them when one is open.
fn with_soundboard_dialog<'a>(
    layers: Element<'a, Message>,
    local: &'a Local,
    app: &'a App,
) -> Element<'a, Message> {
    let dialog = soundboard::dialog(
        app,
        &local.soundboard,
        &local.media.images,
        local.media.elapsed,
    );
    match dialog {
        // A dialog over everything: a click beside it does nothing (Escape or its buttons
        // close it), as the original's modals. Nothing under it floats over it (#660).
        Some(dialog) => stack![crate::widgets::covered::covered(layers)]
            .push(mouse_area(
                container(space().width(Fill).height(Fill)).style(|_: &crate::theme::Theme| {
                    container::Style {
                        background: Some(crate::theme::palette::scrim(0.5).into()),
                        ..container::Style::default()
                    }
                }),
            ))
            .push(container(dialog.map(Message::Soundboard)).center(Fill))
            .into(),
        None => stack![layers].into(),
    }
}

/// `screen` with the call bar's "More options" menu while it is open.
/// `screen` with the open camera menu over it.
fn camera_menu_over<'a>(
    screen: Element<'a, Message>,
    local: &Local,
    app: &App,
) -> Element<'a, Message> {
    match (
        &local.camera.menu,
        call::camera_menu::menu(app, &local.camera),
    ) {
        (Some(state), Some(menu)) => call::camera_menu::view(screen, &menu, state, Message::Camera),
        _ => alone(screen),
    }
}

/// `screen` with "Camera preview" over it while the store's preview is open, and the
/// camera's notice modal over that.
fn camera_over<'a>(screen: Element<'a, Message>, local: &Local, app: &App) -> Element<'a, Message> {
    let screen = match camera_preview::model(app, true) {
        Some(preview) => camera_preview::over(
            screen,
            &preview,
            Some(&local.media.frames),
            Message::CameraPreview,
        ),
        None => alone(screen),
    };
    match camera_preview::notice_modal(app) {
        Some(alert) => modals::voice_refusal::over(screen, &alert, Message::CameraNotice),
        None => alone(screen),
    }
}

/// Follows the store after a snapshot: a new camera toast (spec §11), a new attachment toast
/// (a save's outcome, a copied link: #1211), a new admin toast ("Password changed": #1551)
/// and "Nickname updated" (#633) show with the menus' toast; the camera menu
/// closes when the client is no longer in voice.
pub fn sync_camera(local: &mut Local, app: &App) {
    local.account.menus.follow_store(app);
    local.account.menus.follow_cosmetics(app);
    local.account.menus.follow_nickname(app);
    if let Some(toast) = camera_preview::take_toast(&mut local.camera, app) {
        local.account.menus.show_toast(&toast);
    }
    if app.voice.connection == flaxative_core::voice::VoiceConnection::Idle {
        local.camera.menu = None;
    }
}

fn more_options_over<'a>(
    screen: Element<'a, Message>,
    local: &Local,
    app: &App,
) -> Element<'a, Message> {
    let screen = match local.call.more_options {
        Some(anchor) => call::more_options::over(
            screen,
            anchor,
            &call::more_options::model(app),
            Message::Call,
        ),
        None => screen,
    };
    call::more_options::modal_over(screen, &local.call, Message::Call)
}

#[cfg(test)]
mod profile_hover_mapping_tests {
    use super::{media::Hovered, profile_hover_user};
    use fluxer_proto::Snowflake;

    #[test]
    fn member_rows_and_activity_cards_share_profile_preload_mapping() {
        let user = Snowflake(42);
        assert_eq!(profile_hover_user(Hovered::MemberRow(user)), Some(user));
        assert_eq!(profile_hover_user(Hovered::ActivityCard(user)), Some(user));
        assert_eq!(profile_hover_user(Hovered::Guild(Snowflake(7))), None);
    }
}
