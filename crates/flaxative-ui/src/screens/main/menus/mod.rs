//! The right-click menus of the sidebar, the guild rail, people and DMs (Daily use spec
//! §3.2 (a)–(f)): a channel row, a category header, a guild icon and the guild header (the
//! sidebar's title, the original's `GuildHeader`), a member list row, a message author's
//! avatar or name, a user mention, and a DM or group DM row of the DM list open their menu
//! at the cursor.
//!
//! What a menu holds is the store's: [`model`] asks `flaxative_core::menus` for the
//! [`MenuModel`] of the [`Target`], and [`items`] turns it into the rows of
//! [`context_menu`](crate::widgets::context_menu) in the same order, a separator between two
//! groups. A row is named by its index among the drawn rows ([`Message::Pick`]), and
//! [`update`] looks its action up in a model built anew ([`open_model`]), so what is picked is
//! what the store says now; "Mark as read" stays there or away as when the menu opened, so a
//! read state that changes under an open menu does not move its rows. The copy rows put up the original's toast ([`channel::toast`],
//! [`guild::toast`], [`dm::toast`]; the user menu's "Copy user ID" has none), as does the
//! status popout's "Copy user ID" ([`State::show_toast`]). Escape and a click outside close
//! the menu.
//!
//! Relationship rows ask first through the store's confirm (the generic confirm of Daily
//! use 33); Shift held on the click sends them confirmed only where
//! [`social::confirm_rule`] lets Shift skip the confirm (`bypassConfirm`). "Change friend
//! nickname" opens [`friend_nickname`](super::modals::friend_nickname) instead of telling
//! the store anything.
//!
//! "Block this banner here" and "Reset banner and font" ask first, with the generic confirm,
//! and their result shows as the toast ([`cosmetics`]).
//!
//! The icons at the end of the rows are the original's (`ContextMenuIcons.tsx`).
//!
//! The administration rows (Server administration 27; spec §3.1 rows 36, 59–68) come from
//! the store's builders as the others; this view gives them their icons, draws "Roles ▸"
//! as checkboxes with each role's colour dot (`ManageRolesMenuItem`), which stays open
//! while roles are ticked (`closeOnChange={false}`), and sends "Duplicate channel" with
//! Shift held as the store's [`with_shift`](flaxative_core::menus::with_shift) says (the copy is
//! made at once, without its modal). The moderation modals the member rows open
//! ([`nickname`], [`timeout`], [`ban`]) keep their fields here ([`Moderation`]) and are
//! drawn over the menu by [`over`].

pub mod channel;
pub mod cosmetics;
pub mod dm;
pub mod guild;
pub mod user;

use flaxative_core::menus::{MenuItem, MenuItemKind, MenuModel, MenuRow, UserMenuContext};
use flaxative_core::social::{self, ConfirmRule};
use flaxative_core::{App, FriendAction, UserAction};
use fluxer_proto::Snowflake;
use iced::Point;
use iced::widget::stack;

use super::Message as MainMessage;
use super::modals::{ban, friend_nickname, nickname, timeout};
use crate::Element;
use crate::theme::icons::IconName;
use crate::theme::palette;
use crate::widgets::context_menu::{self, Item, Menu};

/// What a menu is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Dedicated Favorites workspace header.
    Favorites,
    /// Shared context menu of a dedicated Favorite category.
    FavoriteCategory,
    Reaction(Reaction),
    /// A text, announcement, voice, link, forum or media channel of a guild.
    Channel(Snowflake),
    /// A category header.
    Category(Snowflake),
    /// A guild icon of the rail, or the guild header.
    Guild(Snowflake),
    /// The empty area of a guild's channel list (`ChannelListContextMenu.tsx`, #663).
    ChannelList(Snowflake),
    /// A user: a member row, a message author, a mention.
    User(UserMenuContext),
    /// A DM or group DM row of the DM list.
    Dm(Snowflake),
    /// A picture, GIF or video of a message, or the media viewer's picture: the media menu
    /// (#1211, `flaxative_core::menus::media`).
    Media {
        channel_id: Snowflake,
        message_id: Snowflake,
        media: flaxative_core::MediaItem,
    },
    /// The roles of a member, from the profile's "Add role" button
    /// (`ManageRolesMenuContent`, #217; `flaxative_core::menus::manage_roles`): drawn over the
    /// profile popout and modal ([`over_profile`]).
    ManageRoles {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// The signed-in member's configured self-assignable roles.
    SelfAssignableRoles {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// The full profile's "More" (#629; `flaxative_core::menus::profile_more`): drawn over the
    /// profile modal ([`over_profile`]).
    ProfileMore(Snowflake),
    /// "More options" of a text file's preview (#377, `flaxative_core::menus::text_preview`):
    /// it opens under the button, right-aligned.
    TextPreview {
        channel_id: Snowflake,
        message_id: Snowflake,
        attachment_id: Snowflake,
    },
}

/// The account, channel and emoji identity a menu was opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reaction {
    viewer: Snowflake,
    channel: Snowflake,
    guild: Option<Snowflake>,
    message: Snowflake,
    emoji: Snowflake,
    owner: Option<Snowflake>,
}

impl Reaction {
    pub(super) fn at(app: &App, channel: Snowflake, message: Snowflake, emoji: Snowflake) -> Option<Self> {
        if ![app.ui.selected_channel, app.chat.threads.open_panel].contains(&Some(channel)) {
            return None;
        }
        let guild = app.channels.by_id.get(&channel)?.guild_id;
        if !crate::widgets::message_content::reactions::visible(app)
            || !flaxative_core::chat::favorites::can_read_source(app, channel, message)
        {
            return None;
        }
        let owner = app.chat.expressions.emoji_guild(emoji);
        for id in [guild, owner].into_iter().flatten() {
            app.guilds.by_id.get(&id)?;
        }
        Some(Self { viewer: app.session.user()?.id, channel, guild, message, emoji, owner })
    }

    fn menu(self, app: &App) -> Option<MenuModel> {
        use flaxative_core::chat::{EmojiRef, expressions::MAX_FAVORITE_EMOJIS, reactions::reactions};
        let id = self.emoji;
        if Self::at(app, self.channel, self.message, id)? != self {
            return None;
        }
        let reaction = reactions(app, self.channel, self.message).into_iter()
            .find(|r| matches!(&r.emoji, EmojiRef::Custom { id: found, .. } if *found == id))?;
        let expressions = &app.chat.expressions;
        let mut rows = Vec::new();
        if let Some(owner) = self.owner {
            let known = expressions.guild_emojis.get(&owner)?.iter().find(|e| e.id == id)?;
            let emoji = EmojiRef::Custom { id, name: known.name.clone(), animated: known.animated };
            let favorites = &expressions.favorite_emojis;
            let saved = favorites.contains(&expressions.emoji_key(&emoji));
            if saved || favorites.len() < MAX_FAVORITE_EMOJIS {
                let (key, label) = if saved {
                    ("emoji-remove", "Remove from Favorites")
                } else {
                    ("emoji-add", "Add to Favorites")
                };
                rows.push(MenuItem::action(key, label, UserAction::ToggleFavoriteEmoji(emoji)));
            }
        }
        rows.push(MenuItem::action("emoji-id", "Copy emoji ID",
            UserAction::CopyId(flaxative_core::IdKind::Emoji, id)));
        let animated = reaction.emoji.reaction_emoji().animated;
        if app.session.endpoints.as_ref().and_then(|endpoints|
            flaxative_core::media_urls::emoji_link(endpoints, id, animated)).is_some() {
            rows.push(MenuItem::action("emoji-url", "Copy emoji URL",
                UserAction::CopyEmojiUrl(id, animated)));
        }
        Some(MenuModel { groups: vec![rows] })
    }
}

/// The menu that is open: what for, where it opened (window coordinates) and which of its
/// submenus is open (by row index).
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    pub target: Target,
    pub position: Point,
    /// Whether the card's top-right corner goes under `position` (a button's bottom-right
    /// corner, `openFromElementBottomRight`) rather than its top-left corner (the cursor).
    pub top_right: bool,
    pub submenu: Option<usize>,
    /// Whether a channel or guild menu opened with "Mark as read" (`None` for a category,
    /// whose row is always there): the row stays as it was while the menu is open, there if
    /// the target was unread and absent if it was read, whatever the read state does since
    /// (`ChannelContextMenu.tsx` and `GuildContextMenu.tsx`:
    /// `preserveInitialMarkAsReadVisibility`, `ChannelMenuData.tsx:217-218`,
    /// `GuildMenuData.tsx:157-158`). So the rows keep their indices, and a [`Message::Pick`]
    /// names the row that was drawn.
    pub mark_read: Option<bool>,
}

/// The menus' view state: the open menu, the toast of the last copy row, the "Change
/// friend nickname" modal, and the notification settings modal a menu opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub open: Option<Open>,
    /// Current account-bound Favorite category menu target.
    pub favorite_category: Option<(super::FavoriteActor, String)>,
    /// The friend nickname modal, while it is open.
    pub nickname: Option<friend_nickname::Form>,
    /// The toast's text and when its clock started (Unix seconds); `None` until the next
    /// snapshot ([`State::sync`]), since the screen's clock is the last snapshot's.
    toast: Option<(String, Option<i64>)>,
    /// The "Notification settings" modal their "Notification settings" rows open (Daily
    /// use 30).
    pub notification_settings: super::modals::notification_settings::State,
    /// The fields of the moderation modal the store has open (Server administration 27).
    pub moderation: Moderation,
    /// The count of each of the store's toasts at the last snapshot (`App::toasts`,
    /// [`State::follow_store`]).
    store_toasts: [u64; 7],
    /// The member menu's cosmetics row asking to confirm ([`cosmetics`]).
    pub cosmetics_confirm: Option<cosmetics::Asked>,
    /// The confirmed cosmetics row whose result the toast is to say.
    cosmetics_pending: Option<cosmetics::Pending>,
    /// How many friend nicknames the store had taken at the last snapshot
    /// ([`friend_nickname::follow`], #633).
    nicknames_saved: u64,
}

/// The fields of the moderation modals: what has been typed or chosen in the one the store
/// has open, each forgotten once it is no longer the open one ([`Moderation::sync`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Moderation {
    pub nickname: Option<nickname::Form>,
    pub timeout: Option<timeout::Form>,
    pub ban: Option<ban::Form>,
}

impl Moderation {
    /// Forgets the fields of every modal the store does not have open, so a modal opens
    /// afresh.
    pub fn sync(&mut self, app: &App) {
        nickname::sync(&mut self.nickname, app);
        timeout::sync(&mut self.timeout, app);
        ban::sync(&mut self.ban, app);
    }
}

/// How long a toast stays, in seconds (as the forum's).
const TOAST_SECONDS: i64 = 3;

impl State {
    /// Closes the open menu, else the nickname modal; whether one was open (the window's
    /// Escape).
    pub fn close(&mut self) -> bool {
        self.open.take().is_some()
            || self.nickname.take().is_some()
            || self.cosmetics_confirm.take().is_some()
    }

    /// Follows the store's answer to the friend nickname modal's "Save": "Nickname updated"
    /// and the modal closes, or it stays open to try again (#633).
    pub fn follow_nickname(&mut self, app: &App) {
        if let Some(toast) =
            friend_nickname::follow(&mut self.nickname, &mut self.nicknames_saved, app)
        {
            self.show_toast(toast);
        }
    }

    /// Puts up the result of a confirmed cosmetics row once a snapshot shows it
    /// ([`cosmetics::follow`]); closes its confirm once the capability is gone.
    pub fn follow_cosmetics(&mut self, app: &App) {
        if !app.cosmetics_supported() {
            self.cosmetics_confirm = None;
        }
        if let Some(toast) = cosmetics::follow(&mut self.cosmetics_pending, app) {
            self.show_toast(&toast);
        }
    }

    /// Brings the toast up to date with a snapshot at `now_unix` (or the toast's timer): a
    /// new toast's clock starts, a toast whose time is over goes.
    pub fn sync(&mut self, now_unix: i64) {
        match &mut self.toast {
            Some((_, shown @ None)) => *shown = Some(now_unix),
            Some((_, Some(shown))) if now_unix - *shown >= TOAST_SECONDS => self.toast = None,
            _ => {}
        }
    }

    /// The toast's text while it shows at `now_unix` (a new one shows until its clock
    /// starts).
    #[must_use]
    pub fn toast(&self, now_unix: i64) -> Option<&str> {
        self.toast
            .as_ref()
            .filter(|(_, shown)| {
                shown.is_none_or(|shown| (0..TOAST_SECONDS).contains(&(now_unix - shown)))
            })
            .map(|(text, _)| text.as_str())
    }

    /// Puts up `text` as the toast, as a copy row does: its clock starts with the next
    /// snapshot (the status popout's "Copy user ID", #597).
    pub fn show_toast(&mut self, text: &str) {
        self.toast = Some((text.to_owned(), None));
    }

    /// Puts up a toast of the store when the store put up a new one since the last
    /// snapshot: an attachment's ("Saved: cat.png", "Link copied to clipboard", #1211), the
    /// settings' ("Password changed", "Roles updated", a recovery kit's failure, #1551), the
    /// friends', invites', DMs', announcements' and thread actions' ("Friend request sent",
    /// "Left community", "DM closed", "Thread deleted", #1552). The original puts them all up
    /// with the one toast of the window (`ToastActionCreators.createToast`); of two in one
    /// snapshot, the later in `App::toasts`' order shows.
    pub fn follow_store(&mut self, app: &App) {
        for (index, (count, toast)) in app.toasts().into_iter().enumerate() {
            if self.store_toasts.get(index) == Some(&count) {
                continue;
            }
            if let Some(seen) = self.store_toasts.get_mut(index) {
                *seen = count;
            }
            if let Some(toast) = toast {
                self.show_toast(toast);
            }
        }
    }

    /// When the running toast goes (Unix seconds): the shell's timer then calls
    /// [`State::sync`], so a toast does not wait for the next snapshot to go.
    #[must_use]
    pub fn toast_until(&self) -> Option<i64> {
        self.toast
            .as_ref()
            .and_then(|(_, shown)| *shown)
            .map(|shown| shown + TOAST_SECONDS)
    }
}

/// What the user did about a menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A right press on a row, a header, an icon, an author or a mention, at `position` in
    /// the window.
    Open { target: Target, position: Point },
    PickEmoji(Reaction, String, flaxative_core::menus::MenuItemId),
    /// A click outside the menu, or Escape.
    Close,
    /// Open the submenu of this row, or with `None` close it.
    Submenu(Option<usize>),
    /// A click on this row (an index among the drawn rows, separators included).
    Pick(usize),
    /// A click on the `item`th row of the submenu of row `row`.
    PickSub { row: usize, item: usize },
    /// Something in the "Change nickname" modal of a member (Server administration 27).
    Nickname(nickname::Message),
    /// Something in the "Timeout" modal.
    Timeout(timeout::Message),
    /// Something in the "Ban member" modal.
    Ban(ban::Message),
    /// A button of the confirm of a cosmetics row, Escape or its backdrop ([`cosmetics`]).
    CosmeticsConfirm(super::message_actions::confirm::Message),
}

/// The menu of `target`, as the store builds it; without "Add note" while streaming privacy
/// hides personal information (`DMListItemMenuGroups.tsx:322`; Settings plan Task 22).
#[must_use]
pub fn model(app: &App, target: Target) -> MenuModel {
    let mut model = store_model(app, target);
    if flaxative_core::settings::streamer::masks(app).personal_information {
        for rows in &mut model.groups {
            rows.retain(|item| item.id.as_str() != "add-note");
        }
        model.groups.retain(|rows| !rows.is_empty());
    }
    model
}

fn store_model(app: &App, target: Target) -> MenuModel {
    match target {
        Target::Favorites => flaxative_core::menus::favorites(app),
        Target::FavoriteCategory => MenuModel::default(),
        Target::Reaction(target) => target.menu(app).unwrap_or_default(),
        Target::Channel(id) => flaxative_core::menus::channel(app, id),
        Target::Category(id) => flaxative_core::menus::category(app, id),
        Target::Guild(id) => flaxative_core::menus::guild(app, id),
        Target::ChannelList(id) => flaxative_core::menus::channel_list(app, id),
        Target::User(context) => flaxative_core::menus::user(app, context),
        Target::Dm(channel_id) => flaxative_core::menus::dm(app, channel_id),
        // A media channel's post hides the download rows (`isMediaDownloadHidden`).
        Target::Media {
            channel_id,
            message_id,
            media,
        } => flaxative_core::menus::media(
            app,
            channel_id,
            message_id,
            media,
            super::forum::media::policy(app, channel_id).downloads,
        ),
        Target::ManageRoles { guild_id, user_id } => {
            flaxative_core::menus::manage_roles(app, guild_id, user_id)
        }
        Target::SelfAssignableRoles { guild_id, user_id } => {
            flaxative_core::menus::self_assignable_roles(app, guild_id, user_id)
        }
        Target::ProfileMore(user_id) => flaxative_core::menus::profile_more(app, user_id),
        Target::TextPreview {
            channel_id,
            message_id,
            attachment_id,
        } => flaxative_core::menus::text_preview(
            app,
            channel_id,
            message_id,
            attachment_id,
            super::forum::media::policy(app, channel_id).downloads
                && app
                    .machine
                    .settings
                    .as_ref()
                    .is_none_or(|settings| settings.chat.settings.show_media_download_button),
        ),
    }
}

/// The menu that is open, as the store builds it now, with "Mark as read" there or not as
/// when it opened ([`Open::mark_read`]).
#[must_use]
pub fn open_model(app: &App, open: &Open) -> MenuModel {
    let mut model = model(app, open.target);
    let Some(opened_unread) = open.mark_read else {
        return model;
    };
    if model.is_empty() || has_mark_read(&model) == opened_unread {
        return model;
    }
    // Where the store puts the row: the guild menu's first group, the channel menu's second
    // (after a voice channel's "Open chat").
    let (group, row) = match open.target {
        Target::Guild(id) => (
            0,
            MenuItem::action("mark-read", "Mark as read", UserAction::MarkGuildRead(id)),
        ),
        Target::Channel(id) => (
            1,
            MenuItem::action("mark-read", "Mark as read", UserAction::MarkRead(id)),
        ),
        Target::Favorites
        | Target::Reaction(_)
        | Target::FavoriteCategory
        | Target::Category(_)
        | Target::ChannelList(_)
        | Target::User(_)
        | Target::Dm(_)
        | Target::Media { .. }
        | Target::ManageRoles { .. }
        | Target::SelfAssignableRoles { .. }
        | Target::ProfileMore(_)
        | Target::TextPreview { .. } => {
            return model;
        }
    };
    if opened_unread {
        while model.groups.len() <= group {
            model.groups.push(Vec::new());
        }
        model.groups[group].insert(0, row);
    } else {
        for rows in &mut model.groups {
            rows.retain(|item| item.id.as_str() != "mark-read");
        }
    }
    model
}

/// Whether `model` has a "Mark as read" row.
fn has_mark_read(model: &MenuModel) -> bool {
    model
        .groups
        .iter()
        .flatten()
        .any(|item| item.id.as_str() == "mark-read")
}

/// The widget's rows for `model`, in its order with a separator between two groups; each
/// row's click is `on(Message::Pick(index))` (a submenu's rows `on(Message::PickSub …)`).
pub fn items<'a, M: Clone + 'a>(model: &MenuModel, on: impl Fn(Message) -> M) -> Vec<Item<'a, M>> {
    items_with(model, on, &|_| None)
}

/// [`items`], the checkboxes of "Roles ▸" with the colour dot of their role in `app`'s
/// guild `guild_id` (`ColorUtils.int2rgb`: a role without a colour has
/// [`NO_ROLE_COLOR`]'s).
pub fn items_in<'a, M: Clone + 'a>(
    app: &App,
    guild_id: Option<Snowflake>,
    model: &MenuModel,
    on: impl Fn(Message) -> M,
) -> Vec<Item<'a, M>> {
    let roles = guild_id.and_then(|guild_id| app.guilds.by_id.get(&guild_id));
    items_with(model, on, &|child: &MenuItem| {
        let role = child.id.as_str().strip_prefix("role-")?.parse().ok()?;
        let color = roles?.roles.get(&Snowflake(role))?.color;
        Some(role_color(color))
    })
}

/// `int2rgb(0)`: the dot of a role without a colour.
pub const NO_ROLE_COLOR: iced::Color = palette::NO_ROLE_COLOR;

/// A role's colour (`0xRRGGBB`, 0 for none) as its dot draws it.
#[must_use]
pub fn role_color(color: u32) -> iced::Color {
    if color == 0 {
        return NO_ROLE_COLOR;
    }
    palette::server_color(color)
}

fn items_with<'a, M: Clone + 'a>(
    model: &MenuModel,
    on: impl Fn(Message) -> M,
    swatch: &dyn Fn(&MenuItem) -> Option<iced::Color>,
) -> Vec<Item<'a, M>> {
    model
        .flatten()
        .into_iter()
        .enumerate()
        .map(|(index, row)| match row {
            MenuRow::Separator => Item::Separator,
            MenuRow::Item(item) => row_item(item, index, &on, swatch),
        })
        .collect()
}

/// One row of the menu at `index`.
fn row_item<'a, M: Clone + 'a>(
    item: &MenuItem,
    index: usize,
    on: &impl Fn(Message) -> M,
    swatch: &dyn Fn(&MenuItem) -> Option<iced::Color>,
) -> Item<'a, M> {
    let pick = on(Message::Pick(index));
    match &item.kind {
        MenuItemKind::Action(_) | MenuItemKind::Disabled | MenuItemKind::DisabledToggle { .. } => {
            Item::Action {
                label: item.label.clone(),
                on_press: pick,
                danger: item.danger,
                hint: item.hint.clone(),
                disabled: matches!(
                    item.kind,
                    MenuItemKind::Disabled | MenuItemKind::DisabledToggle { .. }
                ),
                icon: icon(item),
            }
        }
        MenuItemKind::Toggle { checked, .. } => Item::Toggle {
            label: item.label.clone(),
            checked: *checked,
            on_toggle: pick,
        },
        MenuItemKind::Submenu { items, on_press } => Item::Submenu {
            label: item.label.clone(),
            items: items
                .iter()
                .enumerate()
                .map(|(sub, child)| {
                    let on_press = on(Message::PickSub {
                        row: index,
                        item: sub,
                    });
                    match child.kind {
                        // "Roles ▸" with MANAGE_ROLES: a checkbox per role.
                        MenuItemKind::Toggle { checked, .. }
                        | MenuItemKind::DisabledToggle { checked } => Item::Check {
                            label: child.label.clone(),
                            checked,
                            disabled: matches!(child.kind, MenuItemKind::DisabledToggle { .. }),
                            swatch: swatch(child),
                            on_toggle: on_press,
                        },
                        _ => Item::Action {
                            label: child.label.clone(),
                            on_press,
                            danger: child.danger,
                            hint: child.hint.clone(),
                            disabled: matches!(child.kind, MenuItemKind::Disabled),
                            icon: None,
                        },
                    }
                })
                .collect(),
            on_press: on_press.as_ref().map(|_| pick),
        },
    }
}

/// The icon at the end of a row (`ContextMenuIcons.tsx`, all 20 px): the rows the original
/// gives one; submenu triggers, the mute submenu's trigger and the checkbox rows have none.
fn icon(item: &MenuItem) -> Option<IconName> {
    Some(match item.id.as_str() {
        // `MessageUserIcon`: `ChatCircleIcon` fill.
        "open-chat" | "message" | "open-dm" => IconName::ChatCircle,
        // `MarkAsReadIcon`: `EyeIcon` fill.
        "mark-read" => IconName::Eye,
        // `InviteIcon`: `UserPlusIcon` fill, also the add-friend row's.
        "invite-people" | "invite-members" | "add-friend" => IconName::UserPlus,
        // `MegaphoneSimpleIcon` fill.
        "follow-channel" => IconName::MegaphoneSimple,
        // `OpenLinkIcon`: `ArrowSquareOutIcon` regular.
        "open-link" => IconName::ArrowSquareOutRegular,
        // `CopyLinkIcon`: `LinkIcon` bold.
        "copy-link" | "copy-channel-link" => IconName::Link,
        // `CreateChannelIcon`: `PlusCircleIcon` fill; `CreateCategoryIcon`: `FolderPlusIcon`
        // fill (#663).
        "create-channel" => IconName::PlusCircle,
        "create-category" => IconName::FolderPlus,
        // `MuteIcon`: `BellSlashIcon` fill.
        "unmute" => IconName::BellSlash,
        // `NotificationSettingsIcon`: `BellIcon` fill.
        "notification-settings" => IconName::Bell,
        // `EditProfileIcon`: `UserCircleIcon` fill (member cosmetics plan Task 30).
        "edit-community-profile" => IconName::UserCircle,
        // `CollapseCategoryIcon`: `CaretDownIcon` bold, turned while collapsed.
        "toggle-collapse" | "toggle-collapse-all" => {
            if item.label.starts_with("Expand") {
                IconName::CaretRight
            } else {
                IconName::CaretDown
            }
        }
        // `ViewProfileIcon`: `UserIcon` fill.
        "view-profile" => IconName::User,
        // `MentionUserIcon`: `AtIcon` bold.
        "mention" => IconName::At,
        // `VoiceCallIcon`: `PhoneIcon` fill.
        "start-voice-call" | "voice-call" => IconName::Phone,
        // `AddNoteIcon`: `NotePencilIcon` fill.
        "add-note" => IconName::NotePencil,
        // `ChangeNicknameIcon`: `PencilSimpleIcon` fill.
        "change-friend-nickname" => IconName::PencilSimple,
        // `RemoveFriendIcon`: `UserMinusIcon` fill.
        "remove-friend" | "remove-from-group" => IconName::UserMinus,
        // `AcceptFriendRequestIcon`: `CheckCircleIcon` fill.
        "accept-friend-request" => IconName::CheckCircle,
        // `IgnoreFriendRequestIcon` and `CloseDMIcon`: `XIcon` bold.
        "ignore-friend-request" | "close-dm" => IconName::X,
        // `ReportMessageIcon`: `FlagIcon` fill.
        "report-message" => IconName::Flag,
        // `BlockUserIcon`: `ProhibitIcon` fill.
        "block" | "unblock" => IconName::Prohibit,
        // `PinIcon`: `PushPinIcon` fill.
        "pin-dm" | "unpin-dm" | "pin-group-dm" | "unpin-group-dm" => IconName::PushPin,
        // `LeaveIcon`: `SignOutIcon` fill.
        "leave-community" | "leave-group" => IconName::SignOut,
        // The guild rail's add button (`AddGuildButton.tsx`): `HouseIcon`, `LinkIcon` bold.
        "create-community" => IconName::House,
        "join-community" => IconName::Link,
        // The administration rows (Server administration 27): `SettingsIcon` (`GearIcon`
        // fill) on "Edit channel" / "Edit category", `CopyIcon` (`CopySimpleIcon` fill) on
        // "Duplicate channel", `DeleteIcon` (`TrashIcon` fill) on the delete rows.
        "edit-channel" | "edit-category" => IconName::Gear,
        "duplicate-channel" => IconName::CopySimple,
        "delete-channel" | "delete-category" => IconName::Trash,
        // `ChangeNicknameIcon` (`PencilSimpleIcon` fill), `TransferOwnershipIcon`
        // (`CrownIcon` fill), `TimeoutIcon` (`ClockIcon` fill, also on "Remove timeout"),
        // `KickMemberIcon` (`BootIcon` fill), `BanMemberIcon` (`GavelIcon` fill).
        "change-nickname" => IconName::PencilSimple,
        "transfer-ownership" => IconName::Crown,
        "timeout-member" | "remove-timeout" => IconName::Clock,
        "kick-member" => IconName::Boot,
        "ban-member" => IconName::Gavel,
        // Member cosmetics (Task 32; no original): "Block this banner here" as "Block",
        // "Reset banner and font" with the counter-clockwise arrow of the sliders' reset.
        "block-nameplate-here" => IconName::Prohibit,
        "reset-member-cosmetics" => IconName::ArrowCounterClockwise,
        // The media menu (`MediaMenuData.tsx`): `FavoriteIcon` (`StarIcon`, filled when
        // saved), `CopyMediaIcon` (`CopySimpleIcon` fill), `DownloadMediaIcon`
        // (`DownloadSimpleIcon` fill; the bundled set has its bold weight), `CopyLinkIcon`,
        // `OpenMediaLinkIcon` (`ArrowSquareOutIcon` regular).
        "favorite" => IconName::StarRegular,
        "unfavorite" => IconName::StarFill,
        "copy-media" => IconName::CopySimple,
        // The full profile's "More" (#629): `CopyIcon`, `VideoCameraIcon`.
        "copy-username" => IconName::Copy,
        "start-video-call" => IconName::VideoCamera,
        // `GlobeIcon`.
        "view-global-profile" | "view-community-profile" => IconName::Globe,
        "download-media" => IconName::DownloadSimple,
        "copy-media-link" => IconName::Link,
        "open-media-link" => IconName::ArrowSquareOutRegular,
        // `CopyIdIcon`: `SnowflakeIcon` regular.
        "copy-channel-id" | "copy-category-id" | "copy-community-id" | "copy-user-id" => {
            IconName::Snowflake
        }
        _ => return None,
    })
}

/// The action of row `row` (and of its submenu's `sub`th row) in `model`: `None` for a
/// separator, a disabled row, or an index the model no longer has.
#[must_use]
pub fn action_at(
    model: &MenuModel,
    row: usize,
    sub: Option<usize>,
) -> Option<(&MenuItem, UserAction)> {
    let rows = model.flatten();
    let MenuRow::Item(item) = rows.get(row)? else {
        return None;
    };
    match (&item.kind, sub) {
        (MenuItemKind::Action(action), None) => Some((item, action.clone())),
        (MenuItemKind::Toggle { action, .. }, None) => Some((item, action.clone())),
        (MenuItemKind::Submenu { on_press, .. }, None) => Some((item, on_press.clone()?)),
        (MenuItemKind::Submenu { items, .. }, Some(sub)) => match &items.get(sub)?.kind {
            MenuItemKind::Action(action) | MenuItemKind::Toggle { action, .. } => {
                Some((&items[sub], action.clone()))
            }
            _ => None,
        },
        _ => None,
    }
}

/// `action` as a click with Shift held (`shift`) sends it: a relationship action that asks
/// first is sent confirmed only where Shift may skip its confirm
/// ([`social::confirm_rule`]); every other action (Close DM, Open DM, Leave group) asks
/// whatever Shift does.
#[must_use]
pub fn with_shift(action: UserAction, shift: bool) -> UserAction {
    match action {
        UserAction::Friend {
            action,
            surface,
            confirmed: false,
        } if shift && social::confirm_rule(&action, surface) == ConfirmRule::ConfirmShiftSkips => {
            UserAction::Friend {
                action,
                surface,
                confirmed: true,
            }
        }
        other => other,
    }
}

/// Applies `message` to the menus' state and says what the store has to be told; a pick
/// closes the menu, and a copy row puts up its toast (its clock starts with the snapshot
/// the copy publishes, [`State::sync`]). `shift`: Shift is held.
pub fn update(state: &mut State, message: Message, app: &App, shift: bool) -> Vec<UserAction> {
    match message {
        Message::Open { target, position } => {
            if target != Target::FavoriteCategory { state.favorite_category = None; }
            state.open = Some(Open {
                target,
                position,
                // A button's menu opens under it, right-aligned.
                top_right: matches!(target, Target::TextPreview { .. } | Target::Favorites),
                submenu: None,
                mark_read: match target {
                    Target::Channel(_) | Target::Guild(_) => {
                        Some(has_mark_read(&model(app, target)))
                    }
                    Target::Favorites
                    | Target::Reaction(_)
        | Target::FavoriteCategory
                    | Target::Category(_)
                    | Target::ChannelList(_)
                    | Target::User(_)
                    | Target::Dm(_)
                    | Target::Media { .. }
                    | Target::ManageRoles { .. }
                    | Target::SelfAssignableRoles { .. }
                    | Target::ProfileMore(_)
                    | Target::TextPreview { .. } => None,
                },
            });
            Vec::new()
        }
        Message::Close => {
            state.open = None;
            state.favorite_category = None;
            Vec::new()
        }
        Message::Submenu(index) => {
            if let Some(open) = &mut state.open {
                open.submenu = index;
            }
            Vec::new()
        }
        Message::PickEmoji(target, instance, key) => {
            if state.open.as_ref().map(|o| o.target) != Some(Target::Reaction(target)) {
                return Vec::new();
            }
            state.open = None;
            if instance != app.session.instance.as_str() {
                return Vec::new();
            }
            // Re-resolve by identity, never by the old index after a guild or prefs update.
            target.menu(app).into_iter().flat_map(|m| m.groups).flatten()
                .find_map(|item| match item.kind {
                    MenuItemKind::Action(action) if item.id == key => Some(action),
                    _ => None,
                }).into_iter().collect()
        }
        Message::Pick(_) | Message::PickSub { .. }
            if matches!(state.open.as_ref().map(|o| o.target), Some(Target::Reaction(_))) =>
        {
            Vec::new()
        }
        Message::Pick(row) => pick(state, app, row, None, shift),
        Message::PickSub { row, item } => pick(state, app, row, Some(item), shift),
        Message::Nickname(message) => {
            nickname::update(&mut state.moderation.nickname, message, app)
        }
        Message::Timeout(message) => timeout::update(&mut state.moderation.timeout, message, app),
        Message::Ban(message) => ban::update(&mut state.moderation.ban, message, app),
        Message::CosmeticsConfirm(message) => {
            use super::message_actions::confirm::Message as Answer;
            match message {
                Answer::Preview => Vec::new(),
                Answer::Cancel => {
                    state.cosmetics_confirm = None;
                    Vec::new()
                }
                Answer::Confirm => match state.cosmetics_confirm.take() {
                    Some(asked) => {
                        state.cosmetics_pending = Some(cosmetics::Pending::new(asked, app));
                        vec![asked.action()]
                    }
                    None => Vec::new(),
                },
            }
        }
    }
}

fn pick(
    state: &mut State,
    app: &App,
    row: usize,
    sub: Option<usize>,
    shift: bool,
) -> Vec<UserAction> {
    let Some(open) = &state.open else {
        return Vec::new();
    };
    let model = open_model(app, open);
    let Some((item, action)) = action_at(&model, row, sub) else {
        return Vec::new();
    };
    // Favorite membership controls carry the rendered actor and absolute desired state.
    // An unscoped delayed row index cannot recompute the opposite operation.
    if matches!(action, UserAction::Settings(flaxative_core::settings::SettingsAction::EditFavoriteChannel(_))) {
        return Vec::new();
    }
    // A role's checkbox in "Roles ▸", or in the profile's roles menu, leaves the menu and
    // its submenu open (`closeOnChange={false}`).
    if (sub.is_some()
        || matches!(
            open.target,
            Target::ManageRoles { .. } | Target::SelfAssignableRoles { .. }
        ))
        && matches!(item.kind, MenuItemKind::Toggle { .. })
    {
        return vec![action];
    }
    let toast = channel::toast(item)
        .or_else(|| guild::toast(item))
        .or_else(|| dm::toast(open.target, item))
        .or_else(|| profile_more_toast(open.target, item));
    state.open = None;
    if let Some(toast) = toast {
        state.show_toast(toast);
    }
    // "Block this banner here" and "Reset banner and font" ask first ([`cosmetics`]).
    if let Some(asked) = cosmetics::Asked::of(&action) {
        state.cosmetics_confirm = Some(asked);
        return Vec::new();
    }
    // "Change friend nickname" opens its modal, which sends the action.
    if let UserAction::Friend {
        action: FriendAction::SetNickname(user_id, current),
        ..
    } = action
    {
        state.nickname = Some(friend_nickname::Form::open(user_id, current));
        return Vec::new();
    }
    // "Duplicate channel" with Shift copies at once (`event.shiftKey`).
    let action = flaxative_core::menus::with_shift(app, action, shift);
    vec![with_shift(action, shift)]
}

/// `base` with the open menu over it, the nickname modal over everything, and the toast
/// while it shows at `now_unix`.
pub fn over<'a>(
    base: Element<'a, MainMessage>,
    state: &State,
    app: &App,
    now_unix: i64,
) -> Element<'a, MainMessage> {
    // Always a stack with `base` first, open or not: a menu opening or closing then leaves
    // the screen's widget state alone (the channel list keeps its scroll position, #647),
    // as `context_menu::view` stacks it.
    let screen = match &state.open {
        // The media viewer's menu goes over the viewer ([`over_lightbox`]).
        Some(open) if over_viewer(app, open) || over_profile_menu(open) => stack![base].into(),
        Some(open) if open.target == Target::FavoriteCategory => {
            let target = state.favorite_category.as_ref().filter(|(actor,id)| {
                actor.matches(app) && app.user_settings.queue.prefs().is_some_and(|prefs| prefs.favorites.categories.iter().any(|category| &category.id == id))
            });
            if let Some((actor, id)) = target {
                context_menu::view(base, Menu {
                    items: vec![
                        Item::Action {
                            label: "Edit category".into(),
                            on_press: MainMessage::RenameFavoriteCategory { actor: actor.clone(), category_id: id.clone() },
                            danger: false, hint: None, disabled: false, icon: Some(IconName::PencilSimple),
                        },
                        Item::Action {
                            label: "Delete category".into(),
                            on_press: MainMessage::DeleteFavoriteCategory { actor: actor.clone(), category_id: id.clone() },
                            danger: true, hint: None, disabled: false, icon: Some(IconName::Trash),
                        },
                    ],
                    anchor: open.position, open_submenu: None,
                    on_submenu: Box::new(|index| MainMessage::Menus(Message::Submenu(index))),
                    on_close: MainMessage::Menus(Message::Close),
                })
            } else {
                stack![base].into()
            }
        }
        Some(open) if open.target == Target::Favorites => {
            // A local editor and an optional real channel membership action on the shared menu.
            let mut items = Vec::new();
            if let Some(channel) = app.ui.selected_channel
                && let Some(actor) = super::FavoriteActor::of(app)
                && let Some(edit) = flaxative_core::settings::favorite_channel_toggle(app, channel)
                && edit.favorite
            {
                items.push(Item::Action {
                    label: "Add current channel".into(),
                    on_press: MainMessage::SetFavoriteChannel { actor, edit },
                    danger: false,
                    hint: None,
                    disabled: false,
                    icon: Some(IconName::PlusCircle),
                });
            }
            items.push(Item::Action {
                label: "Create category".into(),
                on_press: MainMessage::BeginFavoriteCategoryEdit {
                    category_id: None,
                    name: String::new(),
                },
                danger: false,
                hint: None,
                disabled: app.user_settings.queue.prefs().is_none(),
                icon: Some(IconName::FolderPlus),
            });
            let model = open_model(app, open);
            if !model.is_empty() {
                items.push(Item::Separator);
                items.extend(self::items(&model, MainMessage::Menus));
            }
            context_menu::view(
                base,
                Menu {
                    items,
                    anchor: open.position,
                    open_submenu: None,
                    on_submenu: Box::new(|index| MainMessage::Menus(Message::Submenu(index))),
                    on_close: MainMessage::Menus(Message::Close),
                },
            )
        }
        Some(open) => {
            let model = open_model(app, open);
            if model.is_empty() {
                stack![base].into()
            } else {
                let items = items_in(app, guild_of(app, open.target), &model, |message| {
                    if let (Target::Reaction(target), Message::Pick(index)) = (open.target, &message)
                        && let Some((item, _)) = action_at(&model, *index, None)
                    {
                        return MainMessage::Menus(Message::PickEmoji(
                            target, app.session.instance.to_string(), item.id.clone(),
                        ));
                    }
                    if let Message::Pick(index) = &message
                        && let Some((_, UserAction::Settings(flaxative_core::settings::SettingsAction::EditFavoriteChannel(edit)))) = action_at(&model, *index, None)
                    {
                        return super::FavoriteActor::of(app).map_or(
                            MainMessage::Menus(Message::Close),
                            |actor| MainMessage::SetFavoriteChannel { actor, edit }
                        );
                    }
                    MainMessage::Menus(message)
                });
                let anchor = if open.top_right {
                    context_menu::top_right_anchor(open.position, &items)
                } else {
                    open.position
                };
                context_menu::view(
                    base,
                    Menu {
                        items,
                        anchor,
                        open_submenu: open.submenu,
                        on_submenu: Box::new(|index| MainMessage::Menus(Message::Submenu(index))),
                        on_close: MainMessage::Menus(Message::Close),
                    },
                )
            }
        }
        None => stack![base].into(),
    };
    let screen = match &state.nickname {
        Some(form) => friend_nickname::over(
            screen,
            &friend_nickname::model(app, form),
            MainMessage::FriendNickname,
        ),
        None => crate::widgets::covered::alone(screen),
    };
    let screen = moderation_over(screen, &state.moderation, app);
    let screen = match cosmetics::confirm_model(state, app) {
        Some(model) => super::message_actions::confirm::over(screen, &model, None, |answer| {
            MainMessage::Menus(Message::CosmeticsConfirm(answer))
        }),
        None => crate::widgets::covered::alone(screen),
    };
    // While the lightbox is open the toast goes over it ([`toast_over_lightbox`]).
    match state.toast(now_unix).filter(|_| !lightbox_open(app)) {
        Some(toast) => super::forum::toast_over(screen, toast),
        None => crate::widgets::covered::alone(screen),
    }
}

/// Whether the media viewer is open: it covers every other layer of the screen.
fn lightbox_open(app: &App) -> bool {
    super::media_viewer::model(app, super::media_viewer::channel_policy(app)).is_some()
}

/// Whether `open` is a media menu while the media viewer is open: it is then drawn over the
/// viewer, which covers every other layer of the screen.
fn over_viewer(app: &App, open: &Open) -> bool {
    matches!(open.target, Target::Media { .. }) && lightbox_open(app)
}

/// `screen` (the media viewer and what its toolbar opens, over the screen) with the toast
/// over it while the viewer is open and the toast shows at `now_unix`: the lightbox's "Copy
/// link" and the media menu's copies and saves confirm over the picture (#638).
pub fn toast_over_lightbox<'a>(
    screen: Element<'a, MainMessage>,
    state: &State,
    app: &App,
    now_unix: i64,
) -> Element<'a, MainMessage> {
    match state.toast(now_unix).filter(|_| lightbox_open(app)) {
        Some(toast) => super::forum::toast_over(screen, toast),
        None => crate::widgets::covered::alone(screen),
    }
}

/// `screen` (the media viewer over the screen) with the media menu opened on the viewer's
/// picture over it (#1211); `screen` alone otherwise.
pub fn over_lightbox<'a>(
    screen: Element<'a, MainMessage>,
    state: &State,
    app: &App,
) -> Element<'a, MainMessage> {
    let Some(open) = state.open.as_ref().filter(|open| over_viewer(app, open)) else {
        return stack![screen].into();
    };
    let model = open_model(app, open);
    if model.is_empty() {
        return stack![screen].into();
    }
    context_menu::view(
        screen,
        Menu {
            items: items(&model, MainMessage::Menus),
            anchor: open.position,
            open_submenu: open.submenu,
            on_submenu: Box::new(|index| MainMessage::Menus(Message::Submenu(index))),
            on_close: MainMessage::Menus(Message::Close),
        },
    )
}

/// The full profile's "Copy username" and "Copy user ID" say "Copied to clipboard"
/// (`TextCopyCommands.copy(…, true)`, #629).
fn profile_more_toast(target: Target, item: &MenuItem) -> Option<&'static str> {
    (matches!(target, Target::ProfileMore(_))
        && matches!(item.id.as_str(), "copy-username" | "copy-user-id"))
    .then_some(guild::COPIED_TO_CLIPBOARD)
}

/// Whether `open` is the profile's roles menu or "More" menu, drawn over the profile
/// ([`over_profile`]).
fn over_profile_menu(open: &Open) -> bool {
    matches!(
        open.target,
        Target::ManageRoles { .. } | Target::SelfAssignableRoles { .. } | Target::ProfileMore(_)
    )
}

/// `screen` (the profile popout and modal over the screen) with the roles menu of their
/// "Add role" over it (#217); `screen` alone otherwise. Its rows are the checkboxes of the
/// community's roles with their colour dots, as `ManageRolesMenuContent` draws them.
pub fn over_profile<'a>(
    screen: Element<'a, MainMessage>,
    state: &State,
    app: &App,
) -> Element<'a, MainMessage> {
    let profile_open = app.profiles.open.is_some()
        || flaxative_core::selectors::profile::profile_modal(app).is_some();
    let Some(open) = state
        .open
        .as_ref()
        .filter(|open| profile_open && over_profile_menu(open))
    else {
        return stack![screen].into();
    };
    let model = open_model(app, open);
    if model.is_empty() {
        return stack![screen].into();
    }
    let items = role_items(app, guild_of(app, open.target), &model, MainMessage::Menus);
    let anchor = if open.top_right {
        context_menu::top_right_anchor(open.position, &items)
    } else {
        open.position
    };
    context_menu::view(
        screen,
        Menu {
            items,
            anchor,
            open_submenu: open.submenu,
            on_submenu: Box::new(|index| MainMessage::Menus(Message::Submenu(index))),
            on_close: MainMessage::Menus(Message::Close),
        },
    )
}

/// [`items_in`] with the top-level checkboxes drawn as the role checkboxes of "Roles ▸"
/// (`CheckboxItem` with the role's dot), not as switches.
pub fn role_items<'a, M: Clone + 'a>(
    app: &App,
    guild_id: Option<Snowflake>,
    model: &MenuModel,
    on: impl Fn(Message) -> M,
) -> Vec<Item<'a, M>> {
    let roles = guild_id.and_then(|guild_id| app.guilds.by_id.get(&guild_id));
    model
        .flatten()
        .into_iter()
        .enumerate()
        .map(|(index, row)| match row {
            MenuRow::Separator => Item::Separator,
            MenuRow::Item(item) => match item.kind {
                MenuItemKind::Toggle { checked, .. } | MenuItemKind::DisabledToggle { checked } => {
                    let swatch = item
                        .id
                        .as_str()
                        .strip_prefix("role-")
                        .and_then(|role| role.parse().ok())
                        .and_then(|role| roles?.roles.get(&Snowflake(role)))
                        .map(|role| role_color(role.color));
                    Item::Check {
                        label: item.label.clone(),
                        checked,
                        disabled: matches!(item.kind, MenuItemKind::DisabledToggle { .. }),
                        swatch,
                        on_toggle: on(Message::Pick(index)),
                    }
                }
                _ => row_item(item, index, &on, &|_| None),
            },
        })
        .collect()
}

/// `screen` with the moderation modal the store has open over it.
fn moderation_over<'a>(
    screen: Element<'a, MainMessage>,
    forms: &Moderation,
    app: &App,
) -> Element<'a, MainMessage> {
    if let Some(model) = nickname::model(app, forms.nickname.as_ref()) {
        return nickname::over(screen, &model, |message| {
            MainMessage::Menus(Message::Nickname(message))
        });
    }
    if let Some(model) = timeout::model(app, forms.timeout.as_ref()) {
        return timeout::over(screen, &model, |message| {
            MainMessage::Menus(Message::Timeout(message))
        });
    }
    if let Some(model) = ban::model(app, forms.ban.as_ref()) {
        return ban::over(screen, &model, |message| {
            MainMessage::Menus(Message::Ban(message))
        });
    }
    crate::widgets::covered::alone(screen)
}

/// Whether a moderation modal of the store is open (the main screen's modal layer).
#[must_use]
pub fn moderation_open(app: &App) -> bool {
    flaxative_core::admin::members::modal(app).is_some_and(|model| {
        matches!(
            model.body,
            flaxative_core::admin::members::ModerationModalBody::Nickname { .. }
                | flaxative_core::admin::members::ModerationModalBody::Timeout { .. }
                | flaxative_core::admin::members::ModerationModalBody::Ban
        )
    })
}

/// The guild whose roles a menu of `target` lists.
fn guild_of(app: &App, target: Target) -> Option<Snowflake> {
    match target {
        Target::User(context) => context.guild_id,
        Target::Guild(id) | Target::ChannelList(id) => Some(id),
        Target::ManageRoles { guild_id, .. } => Some(guild_id),
        Target::SelfAssignableRoles { guild_id, .. } => Some(guild_id),
        Target::Favorites | Target::FavoriteCategory | Target::Reaction(_) | Target::ProfileMore(_) => None,
        Target::Media { channel_id: id, .. }
        | Target::TextPreview { channel_id: id, .. }
        | Target::Channel(id)
        | Target::Category(id)
        | Target::Dm(id) => app
            .channels
            .by_id
            .get(&id)
            .and_then(|channel| channel.guild_id),
    }
}

/// `content` that opens the menu of `target` on a right press, where the cursor is.
pub(super) fn trigger<'a>(
    content: Element<'a, MainMessage>,
    target: Target,
) -> Element<'a, MainMessage> {
    super::message_actions::row_input(
        content,
        move |position| MainMessage::Menus(Message::Open { target, position }),
        None,
    )
}
