//! The friends page (Daily use spec §3.5;
//! `fork:fluxer_app/src/features/channel/components/direct_message/DMFriendsView.{tsx,module.css}`,
//! `friends/{FriendListItem,FriendsListSection,EmptyStateView}.{tsx,module.css}`,
//! `direct_message/{AddFriendView,AddFriendForm}.{tsx,module.css}`).
//!
//! ```text
//! | (people) My friends | [Online] All  Pending (2)  [Add friend]   |  3.5 rem header
//! | [ (search) Search online friends                              ] |
//! | ONLINE — 2                                                      |
//! | (o) Ada L.  ada          Online                  (chat) (more)  |  2.25 rem avatar
//! ```
//!
//! What is shown (tabs, badge, sections, rows, buttons, empty states, the "Add friend" form's
//! texts and answer) is the store's [`friends_page`](flaxative_core::social::friends_page);
//! this module keeps what is typed into "Add friend", the open "More" menu and whether the
//! page was opened over a selected DM ([`State`]), and draws it ([`list`], [`add`]). The page
//! shows in place of the channel view while the DMs are selected and no DM is
//! ([`shown`]); the DM list's "Friends" entry opens it. The "Active now" sidebar uses
//! sharing-aware voice activity. A row's "More" menu is the store's with "Start video call" after "Start
//! voice call" ([`more_menu`], Camera plan Task 14).

mod active_now;
pub mod add;
pub mod list;

use flaxative_core::social::{FriendButton, friend_more_menu};
use flaxative_core::{App, FriendsTab, ProfileTab, UserAction};
use fluxer_proto::Snowflake;
use iced::{Point, Rectangle};

use crate::Element;

/// "Friends", the DM list's entry for the page (`DirectMessageList.tsx`, `FRIENDS_DESCRIPTOR`).
pub const FRIENDS: &str = "Friends";

/// The page's own state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// What is typed into "Add friend".
    pub input: String,
    /// The friend whose "More" menu is open, and where.
    pub menu: Option<(Snowflake, Point)>,
    /// Friends covers this DM until the user reopens it or selects another channel.
    /// `None`: the page shows only while no channel is selected.
    pub opened_over: Option<Snowflake>,
    /// The "Add friend" answer was "Friend request sent" at the last snapshot.
    sent: bool,
}

impl State {
    /// Takes in a new snapshot: once the store says the request was sent, the field empties
    /// (`setInput('')`, `AddFriendForm.tsx:111`); a refused one keeps what was typed.
    pub fn sync(&mut self, app: &App) {
        // A later return to the old DM must not reopen Friends.
        if app.ui.selected_guild.is_none() && self.opened_over != app.ui.selected_channel {
            self.opened_over = None;
        }
        let sent = matches!(
            app.social.add_friend.status,
            Some(flaxative_core::social::AddFriendStatus::Sent(_))
        );
        if sent && !self.sent {
            self.input.clear();
        }
        self.sent = sent;
    }
}

/// What the user did on the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The DM list's "Friends" entry.
    Open,
    Tab(FriendsTab),
    Search(String),
    /// A row's button (Shift is the window's, applied by [`update`]).
    Button(FriendButton),
    /// A row's "More" button, with its bounds.
    More {
        user_id: Snowflake,
        bounds: Rectangle,
    },
    /// An item of the "More" menu, by its id ([`more_menu`]).
    MenuAction(flaxative_core::menus::MenuItemId),
    CloseMenu,
    /// A click on a row: the user's profile.
    OpenProfile(Snowflake),
    /// Open a known Active now room without connecting.
    OpenActivity(Snowflake),
    /// Open an already connected room or join it, after a fresh eligibility check.
    JoinActivity(Snowflake),
    /// A click on a row's community tag chip (#1530): its tag card (`main::update` takes it
    /// before it gets here).
    OpenTagCard {
        guild_id: Snowflake,
        bounds: Rectangle,
    },
    /// "Add friend": the field changed.
    Input(String),
    /// "Send request", or Enter in the field.
    Submit,
}

/// Whether the friends page shows in place of the channel view: the DMs are selected and
/// no DM is, or the page was opened over the DM that is still selected.
#[must_use]
pub fn shown(app: &App, state: &State) -> bool {
    app.ui.selected_guild.is_none()
        && (app.ui.selected_channel.is_none() || app.ui.selected_channel == state.opened_over)
}

/// Applies `message` to the page's state and says what the store has to be told. `shift`:
/// Shift is held, which skips the confirms that let it (`FriendButton::action`).
pub fn update(state: &mut State, message: Message, app: &App, shift: bool) -> Vec<UserAction> {
    match message {
        Message::Open => {
            state.menu = None;
            // Leaving a guild selects the DM that was open last, which the page then covers.
            state.opened_over = if app.ui.selected_guild.is_none() {
                app.ui.selected_channel
            } else {
                app.ui.last_channel_per_guild.get(&None).copied()
            };
            let tab = app.social.friends_tab;
            let mut actions = Vec::new();
            if app.ui.selected_guild.is_some() {
                actions.push(UserAction::SelectGuild(None));
            }
            actions.push(UserAction::OpenFriends(tab));
            actions
        }
        Message::Tab(tab) => {
            state.menu = None;
            vec![UserAction::OpenFriends(tab)]
        }
        Message::Search(text) => vec![UserAction::FriendsSearch(text)],
        Message::Button(button) => {
            state.menu = None;
            button.action(shift).into_iter().collect()
        }
        Message::More { user_id, bounds } => {
            state.menu = if state.menu.is_some_and(|(open, _)| open == user_id) {
                None
            } else {
                Some((user_id, Point::new(bounds.x, bounds.y + bounds.height)))
            };
            Vec::new()
        }
        Message::MenuAction(id) => {
            let Some((user_id, _)) = state.menu.take() else {
                return Vec::new();
            };
            let model = more_menu(app, user_id);
            let Some(action) = model
                .groups
                .iter()
                .flatten()
                .find_map(|item| match &item.kind {
                    flaxative_core::menus::MenuItemKind::Action(action) if item.id == id => {
                        Some(action.clone())
                    }
                    _ => None,
                })
            else {
                return Vec::new();
            };
            // "Remove friend" of the menu skips its confirm with Shift.
            let action = match action {
                UserAction::Friend {
                    action,
                    surface,
                    confirmed,
                } => UserAction::Friend {
                    confirmed: confirmed
                        || (shift
                            && flaxative_core::social::confirm_rule(&action, surface)
                                == flaxative_core::social::ConfirmRule::ConfirmShiftSkips),
                    action,
                    surface,
                },
                other => other,
            };
            vec![action]
        }
        // `main::update` takes a chip click before it gets here.
        Message::OpenTagCard { .. } => Vec::new(),
        Message::CloseMenu => {
            state.menu = None;
            Vec::new()
        }
        Message::OpenProfile(user_id) => vec![UserAction::OpenProfileModal {
            user_id,
            guild_id: None,
            tab: ProfileTab::Overview,
        }],
        Message::OpenActivity(channel) | Message::JoinActivity(channel) => active_now::navigate(
            state,
            app,
            channel,
            matches!(message, Message::JoinActivity(_)),
        ),
        Message::Input(text) => {
            state.input = text;
            Vec::new()
        }
        Message::Submit => {
            let text = state.input.trim().to_owned();
            if text.is_empty() {
                return Vec::new();
            }
            vec![UserAction::Friend {
                action: flaxative_core::FriendAction::SendByTag(text),
                surface: flaxative_core::FriendSurface::FriendsRow,
                confirmed: false,
            }]
        }
    }
}

/// The page, in place of the channel view and its header.
pub fn view<'a>(
    app: &'a App,
    state: &'a State,
    media: &super::media::State,
) -> Element<'a, Message> {
    let page = flaxative_core::social::friends_page(app);
    let list = list::view(app, &page, state, media);
    if active_now::visible(app, media.window_width) {
        iced::widget::row![list, active_now::view(app, media)].into()
    } else {
        list
    }
}

/// The "More" menu of `user_id`'s row (`FriendListItem.tsx:206-216`): the store's
/// [`friend_more_menu`] with "Start video call" right after "Start voice call", which starts
/// the same call (`StartVideoCallMenuItem`: the call kind only changes the original's
/// confirm, which this client does not ask; the camera stays off).
#[must_use]
pub fn more_menu(app: &App, user_id: Snowflake) -> flaxative_core::menus::MenuModel {
    use flaxative_core::menus::{MenuItem, MenuItemKind};
    let mut model = friend_more_menu(app, user_id);
    for group in &mut model.groups {
        let voice = group
            .iter()
            .position(|item| item.id.as_str() == "start-voice-call");
        if let Some(index) = voice
            && let MenuItemKind::Action(UserAction::StartCall(channel_id)) = group[index].kind
        {
            group.insert(
                index + 1,
                MenuItem::action(
                    "start-video-call",
                    "Start video call",
                    UserAction::StartCall(channel_id),
                ),
            );
        }
    }
    model
}

/// `base` with the open "More" menu over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some((user_id, anchor)) = state.menu else {
        return crate::widgets::covered::alone(base);
    };
    let model = more_menu(app, user_id);
    let items = menu_items(&model, &{
        let wrap = wrap.clone();
        move |id| wrap(Message::MenuAction(id))
    });
    crate::widgets::context_menu::view(
        base,
        crate::widgets::context_menu::Menu {
            items,
            anchor,
            open_submenu: None,
            on_submenu: Box::new({
                let wrap = wrap.clone();
                move |_| wrap(Message::CloseMenu)
            }),
            on_close: wrap(Message::CloseMenu),
        },
    )
}

/// The avatars the page shows, for `media::wanted`.
#[must_use]
pub fn avatars(app: &App, state: &State, window_width: Option<f32>) -> Vec<flaxative_core::Avatar> {
    if !shown(app, state) {
        return Vec::new();
    }
    let mut avatars: Vec<_> = flaxative_core::social::friends_page(app)
        .sections
        .into_iter()
        .flat_map(|section| section.rows)
        .map(|row| row.avatar)
        .collect();
    if active_now::visible(app, window_width) {
        avatars.extend(active_now::avatars(app));
    }
    avatars
}

/// Does the active-now sidebar need images at this window width?
pub(crate) fn active_now_visible(app: &App, state: &State, window_width: Option<f32>) -> bool {
    shown(app, state) && active_now::visible(app, window_width)
}

/// The rows of `model` for `widgets::context_menu`, each sending what `on_item` makes of
/// its id; the friend row's menu has plain rows only.
fn menu_items<'a, M: Clone + 'a>(
    model: &flaxative_core::menus::MenuModel,
    on_item: &impl Fn(flaxative_core::menus::MenuItemId) -> M,
) -> Vec<crate::widgets::context_menu::Item<'a, M>> {
    use crate::widgets::context_menu::Item;
    use flaxative_core::menus::{MenuItemKind, MenuRow};
    model
        .flatten()
        .into_iter()
        .filter_map(|row| match row {
            MenuRow::Item(each) => match &each.kind {
                MenuItemKind::Action(_) => Some(Item::Action {
                    label: each.label.clone(),
                    on_press: on_item(each.id.clone()),
                    danger: each.danger,
                    hint: each.hint.clone(),
                    disabled: false,
                    icon: None,
                }),
                MenuItemKind::Toggle { .. }
                | MenuItemKind::DisabledToggle { .. }
                | MenuItemKind::Submenu { .. }
                | MenuItemKind::Disabled => None,
            },
            MenuRow::Separator => Some(Item::Separator),
        })
        .collect()
}
