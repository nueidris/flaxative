//! The channel and category menus (Daily use spec §3.2 (a)–(c)), and what their copy rows
//! do.
//!
//! As the original's desktop menus (`AM/ChannelContextMenu.tsx`,
//! `AM/items/ChannelMenuData.tsx:429-632`, `AM/CategoryContextMenu.tsx`,
//! `AM/items/CategoryMenuData.tsx:263-339`), with the rows of features not built here left
//! out (favourites, "Delete my messages", P2P calls: spec §3.2 "O"). In developer mode
//! "Debug channel" opens the copy row's group ([`crate::record_debug`], #1243); the
//! mature-content reset beside it is not built (no mature-content gate).
//!
//! The administration rows (Server administration 20; spec §3.1 rows 59–61): "Edit
//! channel" and "Duplicate channel" in their own group after the notification rows, "Delete
//! channel" (red) in the last group (`ChannelMenuData.tsx:561-617`); "Edit category" and
//! "Delete category" in one group before the copy row (`CategoryMenuData.tsx:291-310`).
//! Each needs MANAGE_CHANNELS in that channel, except "Edit channel", which a voice
//! channel's UPDATE_RTC_REGION also opens (`canEditChannel`); an edit row shows only when
//! [`perms::channel_tabs`] has a tab to open, and "Duplicate channel" only for a type the
//! client can create ([`channel_create::channel_types`]).

use fluxer_proto::{Channel, ChannelType, Permissions, Snowflake};

use super::{MenuItem, MenuItemId, MenuItemKind, MenuModel, mute};
use crate::admin::{AdminAction, ChannelAdminAction, perms};
use crate::app::App;
use crate::channels::Channels;
use crate::chat::ClipboardWrite;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, IdKind, InviteAction, MuteTarget, UserAction};
use crate::session::Session;
use crate::settings::SettingsAction;
use crate::{channel_create, invites, notif_settings, read_state, selectors};

/// `EDIT_CHANNEL_DESCRIPTOR`.
pub const EDIT_CHANNEL: &str = "Edit channel";
/// `DUPLICATE_CHANNEL_DESCRIPTOR`.
pub const DUPLICATE_CHANNEL: &str = "Duplicate channel";
/// `DELETE_CHANNEL_DESCRIPTOR` (`ChannelMessageDescriptors.ts:29`).
pub const DELETE_CHANNEL: &str = "Delete channel";
/// `EDIT_CATEGORY_DESCRIPTOR`.
pub const EDIT_CATEGORY: &str = "Edit category";
/// `DELETE_CATEGORY_DESCRIPTOR` (`ChannelMessageDescriptors.ts:33`).
pub const DELETE_CATEGORY: &str = "Delete category";

/// The menu of a text, announcement, voice, link, forum or media channel of a guild; empty
/// for anything else (a thread has the thread menu, a DM the DM menu).
#[must_use]
pub fn channel(app: &App, channel_id: Snowflake) -> MenuModel {
    let Some(channel) = app.channels.by_id.get(&channel_id) else {
        return MenuModel::default();
    };
    let Some(guild_id) = channel.guild_id else {
        return MenuModel::default();
    };
    let kind = channel.r#type;
    let text = matches!(
        kind,
        ChannelType::GuildText | ChannelType::GuildAnnouncement
    );
    let voice = kind == ChannelType::GuildVoice;
    let link = kind == ChannelType::GuildLink;
    let thread_only = matches!(kind, ChannelType::GuildForum | ChannelType::GuildMedia);
    if !(text || voice || link || thread_only) || !app.guilds.by_id.contains_key(&guild_id) {
        return MenuModel::default();
    }

    let mut voice_items = Vec::new();
    if voice {
        voice_items.push(MenuItem::action(
            "open-chat",
            "Open chat",
            UserAction::SelectChannel(channel_id),
        ));
    }

    let mut meta = Vec::new();
    if read_state::has_unread_messages(app, channel_id) {
        meta.push(MenuItem::action(
            "mark-read",
            "Mark as read",
            UserAction::MarkRead(channel_id),
        ));
    }

    let mut invite = Vec::new();
    if !thread_only && invites::can_invite(app, channel_id) {
        invite.push(MenuItem::action(
            "invite-people",
            "Invite people",
            UserAction::Invite(InviteAction::Create { channel_id }),
        ));
    }
    // `canFollowAnnouncementChannel`.
    if kind == ChannelType::GuildAnnouncement && selectors::can_follow(app) {
        invite.push(MenuItem::action(
            "follow-channel",
            "Follow channel",
            UserAction::OpenFollowChannel { channel_id },
        ));
    }
    if link && let Some(url) = link_url(channel) {
        invite.push(MenuItem::action(
            "open-link",
            "Open link",
            UserAction::OpenExternal {
                url: url.to_owned(),
            },
        ));
        invite.push(MenuItem::action(
            "copy-link",
            "Copy link",
            UserAction::CopyLinkChannelUrl(channel_id),
        ));
    }
    invite.push(MenuItem::action(
        "copy-channel-link",
        "Copy channel link",
        UserAction::CopyChannelLink(channel_id),
    ));

    // The mute row leads the group of "Notification settings" (`showMuteMenuItem`:
    // `GUILD_TEXT_BASED_CHANNEL_TYPES` or a thread-only channel).
    let mut notifications = Vec::new();
    if !link {
        notifications.push(mute::item(
            app,
            MuteTarget::Channel(channel_id),
            "Mute channel",
        ));
    }
    notifications.push(MenuItem::action(
        "notification-settings",
        "Notification settings",
        UserAction::OpenNotificationSettings { guild_id },
    ));

    let (manage, destructive) = channel_admin_rows(app, channel);

    // Favorite channels are account preferences (field 40), not saved-message bookmarks.
    // Only channels the current account can see are offered here.
    if let Some(current) = app.user_settings.queue.prefs()
        && let Some(edit) = crate::settings::favorite_channel_toggle(app, channel_id)
    {
        let favorite = !edit.favorite;
        invite.push(MenuItem::action(
            "favorite-channel",
            if favorite {
                "Remove from Favorite channels"
            } else {
                "Add to Favorite channels"
            },
            UserAction::Settings(SettingsAction::EditFavoriteChannel(edit)),
        ));
        if favorite && !current.favorites.categories.is_empty() {
            let move_to = |category_id| {
                UserAction::Settings(SettingsAction::MoveFavoriteChannel(
                    fluxer_proto::prefs::FavoriteChannelCategoryEdit {
                        channel_id: channel_id.to_string(),
                        guild_id: guild_id.to_string(),
                        category_id,
                    },
                ))
            };
            let mut targets = vec![MenuItem::action(
                "favorite-move-ungrouped",
                "Uncategorized",
                move_to(None),
            )];
            let mut categories = current.favorites.categories.iter().collect::<Vec<_>>();
            categories.sort_by_key(|category| category.position);
            targets.extend(categories.into_iter().map(|category| {
                MenuItem::action(
                    MenuItemId::from(format!("favorite-move-{}", category.id)),
                    category.name.clone(),
                    move_to(Some(category.id.clone())),
                )
            }));
            invite.push(MenuItem {
                id: MenuItemId::from("favorite-move-to"),
                label: "Move Favorite to".into(),
                kind: MenuItemKind::Submenu {
                    items: targets,
                    on_press: None,
                },
                danger: false,
                hint: None,
            });
        }
    }

    // `debugItems`: "Debug channel" in developer mode (#1243), then the copy row.
    let mut ids: Vec<MenuItem> = debug_channel(app, channel_id).into_iter().collect();
    ids.push(MenuItem::action(
        "copy-channel-id",
        "Copy channel ID",
        UserAction::CopyId(IdKind::Channel, channel_id),
    ));

    MenuModel {
        groups: vec![
            voice_items,
            meta,
            invite,
            notifications,
            manage,
            ids,
            destructive,
        ],
    }
}

/// "Debug channel" (developer mode, [`crate::record_debug`]).
pub(super) fn debug_channel(app: &App, channel_id: Snowflake) -> Option<MenuItem> {
    crate::record_debug::row_if_shown(
        app,
        crate::record_debug::RecordDebug {
            kind: crate::record_debug::RecordKind::Channel,
            id: channel_id,
        },
    )
}

/// The user's permissions in `channel`; none while logged out.
fn mine(app: &App, channel: &Channel) -> Permissions {
    app.session.user().map_or(Permissions::empty(), |me| {
        app.guilds.permissions_in(me.id, channel)
    })
}

fn open_settings(channel_id: Snowflake) -> UserAction {
    UserAction::Admin(AdminAction::OpenChannelSettings {
        channel_id,
        tab: None,
    })
}

fn delete(channel_id: Snowflake) -> UserAction {
    UserAction::Admin(AdminAction::Channel(ChannelAdminAction::Delete {
        channel_id,
        confirmed: false,
    }))
}

/// The same current permission and supported settings tabs for a channel's menu and row action.
#[must_use]
pub fn can_edit_channel(app: &App, channel_id: Snowflake) -> bool {
    app.channels.by_id.get(&channel_id).is_some_and(|channel| {
        let mine = mine(app, channel);
        (mine.contains(Permissions::MANAGE_CHANNELS)
            || (channel.r#type == ChannelType::GuildVoice
                && mine.contains(Permissions::UPDATE_RTC_REGION)))
            && !perms::channel_tabs(app, channel_id).is_empty()
    })
}

/// "Edit channel" and "Duplicate channel" (the manage group), and "Delete channel" (the
/// destructive group).
fn channel_admin_rows(app: &App, channel: &Channel) -> (Vec<MenuItem>, Vec<MenuItem>) {
    let mine = mine(app, channel);
    let manage_channels = mine.contains(Permissions::MANAGE_CHANNELS);
    let mut manage = Vec::new();
    if can_edit_channel(app, channel.id) {
        manage.push(MenuItem::action(
            MenuItemId::EDIT_CHANNEL,
            EDIT_CHANNEL,
            open_settings(channel.id),
        ));
    }
    let threads = channel
        .guild_id
        .is_some_and(|guild_id| perms::threads_active(app, guild_id));
    if manage_channels && channel_create::channel_types(threads).contains(&channel.r#type) {
        manage.push(MenuItem::action(
            MenuItemId::DUPLICATE_CHANNEL,
            DUPLICATE_CHANNEL,
            UserAction::Admin(AdminAction::Channel(ChannelAdminAction::OpenDuplicate {
                channel_id: channel.id,
            })),
        ));
    }
    let mut destructive = Vec::new();
    if manage_channels {
        destructive.push(
            MenuItem::action(
                MenuItemId::DELETE_CHANNEL,
                DELETE_CHANNEL,
                delete(channel.id),
            )
            .with_danger(),
        );
    }
    (manage, destructive)
}

/// What a menu row sends when clicked with Shift held (`shift`): "Duplicate channel" with
/// Shift copies the channel at once under its own name, without the modal
/// (`ChannelMenuData.handleDuplicateChannel`, `event.shiftKey`); every other action is
/// sent as it is.
#[must_use]
pub fn with_shift(app: &App, action: UserAction, shift: bool) -> UserAction {
    match action {
        UserAction::Admin(AdminAction::Channel(ChannelAdminAction::OpenDuplicate {
            channel_id,
        })) if shift => match app.channels.by_id.get(&channel_id) {
            Some(source) => {
                UserAction::Admin(AdminAction::Channel(ChannelAdminAction::Duplicate {
                    channel_id,
                    name: source.name.clone().unwrap_or_default(),
                }))
            }
            None => UserAction::Admin(AdminAction::Channel(ChannelAdminAction::OpenDuplicate {
                channel_id,
            })),
        },
        other => other,
    }
}

/// The menu of a category.
#[must_use]
pub fn category(app: &App, category_id: Snowflake) -> MenuModel {
    let Some(category) = app.channels.by_id.get(&category_id) else {
        return MenuModel::default();
    };
    let Some(guild_id) = category.guild_id else {
        return MenuModel::default();
    };
    if category.r#type != ChannelType::GuildCategory {
        return MenuModel::default();
    }

    // Always there; disabled when nothing in the category is unread.
    let mark_read = if read_state::category_has_unread(app, category_id) {
        MenuItem::action(
            "mark-read",
            "Mark as read",
            UserAction::MarkCategoryRead(category_id),
        )
    } else {
        MenuItem {
            id: "mark-read".into(),
            label: "Mark as read".to_owned(),
            kind: MenuItemKind::Disabled,
            danger: false,
            hint: None,
        }
    };

    let collapsed = notif_settings::is_collapsed(app, category_id);
    let all_collapsed = notif_settings::all_categories_collapsed(app, guild_id);
    let collapse = vec![
        MenuItem::action(
            "toggle-collapse",
            if collapsed {
                "Expand category"
            } else {
                "Collapse category"
            },
            UserAction::ToggleCategory {
                channel_id: category_id,
            },
        ),
        MenuItem::action(
            "toggle-collapse-all",
            if all_collapsed {
                "Expand all categories"
            } else {
                "Collapse all categories"
            },
            UserAction::CollapseAllCategories {
                guild_id,
                collapse: !all_collapsed,
            },
        ),
    ];

    let mut manage = Vec::new();
    if mine(app, category).contains(Permissions::MANAGE_CHANNELS) {
        if !perms::channel_tabs(app, category_id).is_empty() {
            manage.push(MenuItem::action(
                MenuItemId::EDIT_CATEGORY,
                EDIT_CATEGORY,
                open_settings(category_id),
            ));
        }
        manage.push(
            MenuItem::action(
                MenuItemId::DELETE_CATEGORY,
                DELETE_CATEGORY,
                delete(category_id),
            )
            .with_danger(),
        );
    }

    // `utilityItems`: "Debug channel" first in developer mode (#1243).
    let mut ids: Vec<MenuItem> = debug_channel(app, category_id).into_iter().collect();
    ids.push(MenuItem::action(
        "copy-category-id",
        "Copy category ID",
        UserAction::CopyId(IdKind::Category, category_id),
    ));

    let mute = vec![mute::item(
        app,
        MuteTarget::Category(category_id),
        "Mute category",
    )];

    MenuModel {
        groups: vec![vec![mark_read], collapse, manage, ids, mute],
    }
}

/// The link channel's URL, if it has one.
fn link_url(channel: &Channel) -> Option<&str> {
    channel
        .url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
}

/// The web app's link to a channel, `{webapp}/channels/{guild|@me}/{channel}`
/// (`buildChannelLink`), on the base of [`crate::chat::actions::message_link`]. `None` for a channel
/// the store does not know.
#[must_use]
pub fn channel_link(app: &App, channel_id: Snowflake) -> Option<String> {
    link_with(&app.session, &app.channels, channel_id)
}

fn link_with(session: &Session, channels: &Channels, channel_id: Snowflake) -> Option<String> {
    let channel = channels.by_id.get(&channel_id)?;
    let base = session
        .endpoints
        .as_ref()
        .map_or(session.instance.as_str(), |endpoints| {
            endpoints.webapp.as_str()
        })
        .trim_end_matches('/');
    let guild = channel
        .guild_id
        .map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
    Some(format!("{base}/channels/{guild}/{channel_id}"))
}

/// The copy rows of the menus: "Copy … ID", "Copy channel link" and a link channel's "Copy
/// link" put their text on the clipboard (the UI shows the original's toast).
pub(crate) fn reduce(
    event: &CoreEvent,
    session: &Session,
    channels: &Channels,
    effects: &mut Effects<'_>,
) {
    let text = match event {
        CoreEvent::User(UserAction::CopyId(_, id)) => Some(id.to_string()),
        CoreEvent::User(UserAction::CopyEmojiUrl(id, animated)) => session
            .endpoints
            .as_ref()
            .and_then(|ep| crate::media_urls::emoji_link(ep, *id, *animated))
            .map(|url| url.to_string()),
        CoreEvent::User(UserAction::CopyChannelLink(channel_id)) => {
            link_with(session, channels, *channel_id)
        }
        CoreEvent::User(UserAction::CopyLinkChannelUrl(channel_id)) => channels
            .by_id
            .get(channel_id)
            .filter(|channel| channel.r#type == ChannelType::GuildLink)
            .and_then(link_url)
            .map(str::to_owned),
        _ => None,
    };
    if let Some(text) = text {
        effects.push(Effect::Clipboard(ClipboardWrite::Text(text)));
    }
}
