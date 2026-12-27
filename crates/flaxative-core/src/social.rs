//! Relationships, the friends page and blocking (Daily use spec §3.5).
//!
//! The user's friends, friend requests and blocks, by the other user's id, from `READY`, the
//! `RELATIONSHIP_*` events and `GET /users/@me/relationships`. They moved here from
//! `chat::dms` (Daily use 11b), which reads them through [`Social::relationship`]; everyone
//! else reads them through [`relationship`].
//!
//! Daily use 15 adds:
//!
//! - the friend actions ([`UserAction::Friend`]): each one asks first, and Shift may skip
//!   that, exactly as the original does for its surface ([`confirm_rule`], spec §3.5's
//!   table). An action that asks opens [`Confirm::Relationship`] in the store's confirm,
//!   which `CloseConfirm` cancels and the same action re-sent with `confirmed: true`
//!   accepts ([`confirm_accept`]). The relationships change only once the server answered
//!   (the `RELATIONSHIP_*` events follow anyway); a failure opens the original's error
//!   dialog ([`Social::error`], closed by `CloseConfirm`).
//! - "Add friend": the tag parsed as `AddFriendForm.tsx` does ([`parse_tag`]) and the
//!   answer's line ([`add_friend_error`]).
//! - the friends page ([`friends_page`]): tabs, pending badge, search, sections, rows and
//!   empty states of `DMFriendsView.tsx`; [`active_now`] supplies the voice activity sidebar.
//! - the blocked users of Settings → Account ([`blocked_users`]), the friend row's "More"
//!   menu ([`friend_more_menu`]), the DM welcome's buttons ([`welcome_buttons`]) and the
//!   confirm texts ([`confirm_text`]).

pub mod active_now;

use std::cmp::Ordering;
use std::collections::HashMap;

use fluxer_proto::models::{FriendRequestByTag, Relationship, RelationshipType};
use fluxer_proto::{ChannelType, GatewayEvent, Snowflake, UserPartial, UserStatus};

use crate::app::App;
use crate::chat::{Confirm, RelationshipConfirm};
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, FriendAction, FriendSurface, FriendsTab, UserAction};
use crate::ids::EffectId;
use crate::media_urls::{Avatar, default_avatar_index, user_avatar};
use crate::menus::{MenuItem, MenuModel};
use crate::presence::CustomStatusView;
use crate::session::Session;

/// "Friend request sent": the toast after a request, and the "Add friend" success line
/// (`OUTGOING_FRIEND_REQUEST_STATUS_DESCRIPTOR`).
pub const FRIEND_REQUEST_SENT: &str = "Friend request sent";
/// The toast after the server took a friend's new nickname (`BaseChangeNicknameModal.tsx`,
/// #633).
pub const NICKNAME_UPDATED: &str = "Nickname updated";
/// "Incoming friend request" under a pending row.
pub const INCOMING_FRIEND_REQUEST: &str = "Incoming friend request";
/// The longest friend nickname (`BaseChangeNicknameModal`, `maxLength` 32).
pub const FRIEND_NICKNAME_MAX_CHARS: usize = 32;
/// The friends page avatar size (`FriendListItem.tsx`, 36 px).
pub const FRIEND_AVATAR_SIZE: u16 = 36;

const NO_USER_FOUND: &str = "No user found with that username.";
const NICKNAME_TOO_LONG: &str = "Nickname must not exceed 32 characters";
const SEND_FAILED_DEFAULT: &str = "Couldn't send the friend request. Try again.";
const FRIENDS_LIST_FULL: &str =
    "Your friends list is full, or theirs is. Remove someone and try again.";
const FRIENDS_DISABLED_TEXT: &str = "Friend requests are turned off on this instance.";

// `APIErrorCodes` (`packages/constants/src/ApiErrorCodes.ts`).
const FRIEND_REQUEST_BLOCKED: &str = "FRIEND_REQUEST_BLOCKED";
const CANNOT_SEND_TO_BLOCKED_USER: &str = "CANNOT_SEND_FRIEND_REQUEST_TO_BLOCKED_USER";
const CANNOT_SEND_TO_SELF: &str = "CANNOT_SEND_FRIEND_REQUEST_TO_SELF";
const ALREADY_FRIENDS: &str = "ALREADY_FRIENDS";
const UNCLAIMED_CANNOT_SEND: &str = "UNCLAIMED_ACCOUNT_CANNOT_SEND_FRIEND_REQUESTS";
const UNCLAIMED_CANNOT_ACCEPT: &str = "UNCLAIMED_ACCOUNT_CANNOT_ACCEPT_FRIEND_REQUESTS";
const EMAIL_VERIFICATION_REQUIRED: &str = "FRIEND_REQUEST_EMAIL_VERIFICATION_REQUIRED";
const FRIENDS_DISABLED: &str = "FRIENDS_DISABLED";
const MAX_FRIENDS: &str = "MAX_FRIENDS";
const NO_USERS_WITH_TAG: &str = "NO_USERS_WITH_FLUXERTAG_EXIST";
const DISCRIMINATOR_REQUIRED: &str = "DISCRIMINATOR_REQUIRED";
const NEW_CONVERSATIONS_LIMITED: &str = "NEW_CONVERSATIONS_LIMITED";
const UNKNOWN_USER: &str = "UNKNOWN_USER";
const CANNOT_BLOCK_SYSTEM_USER: &str = "CANNOT_BLOCK_SYSTEM_USER";

/// Relationships and the friends page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Social {
    /// Friends, requests and blocks, by the other user's id.
    pub relationships: HashMap<Snowflake, Relationship>,
    /// The friends page tab that is shown.
    pub friends_tab: FriendsTab,
    /// What is typed in the friends page's search field (one field for every tab).
    pub search: String,
    /// The "Add friend" tab.
    pub add_friend: AddFriendState,
    /// The last toast put up ("Friend request sent"), kept until the next.
    pub toast: Option<String>,
    /// How many toasts were put up: each event that sets the toast counts one, the same
    /// text again included (`App::run`). The screen shows the toast when this changes
    /// (#1552).
    pub toasts: u64,
    /// The error dialog of a failed relationship request, until `CloseConfirm`.
    pub error: Option<RelationshipError>,
    /// Why the last "Change friend nickname" was not sent (the form's message).
    pub nickname_error: Option<String>,
    /// How many friend nicknames the server took: the UI puts up "Nickname updated" and
    /// closes the modal for each new one (#633).
    pub nicknames_saved: u64,
    /// Requests on their way, for their failure.
    requests: HashMap<EffectId, Request>,
}

/// The "Add friend" tab: what was sent last and its answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddFriendState {
    /// `Username#0000` as typed when "Send request" was pressed; emptied once sent
    /// (`setInput('')`).
    pub input: String,
    /// The line under the field.
    pub status: Option<AddFriendStatus>,
}

/// The line under the "Add friend" field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddFriendStatus {
    /// The request is on its way (the button spins).
    Sending,
    /// "Friend request sent".
    Sent(String),
    /// Why it was not sent.
    Error(String),
}

/// An error dialog (`RelationshipErrorModalUtils.tsx`, `useLeaveGroup.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelationshipError {
    pub title: String,
    pub message: String,
}

impl RelationshipError {
    pub(crate) fn new(title: &str, message: &str) -> Self {
        Self {
            title: title.to_owned(),
            message: message.to_owned(),
        }
    }
}

/// Whether an action asks first, and whether Shift skips the asking (spec §3.5's table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConfirmRule {
    /// It acts at once.
    None,
    /// It asks first; Shift does not skip it (the original passes no `bypassConfirm`).
    Confirm,
    /// It asks first, unless Shift is held (`shouldBypassRelationshipConfirmation`).
    ConfirmShiftSkips,
}

/// A request on its way, by what it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    ByTag,
    Send(Snowflake),
    Accept(Snowflake),
    Ignore(Snowflake),
    Cancel(Snowflake),
    Remove(Snowflake),
    Block(Snowflake),
    Unblock(Snowflake),
    Nickname(Snowflake),
}

/// The relationship with `user`, if there is one.
#[must_use]
pub fn relationship(app: &App, user: Snowflake) -> Option<&Relationship> {
    app.social.relationship(user)
}

/// Whether the action asks first from `surface`, and whether Shift may skip that
/// (`RelationshipActionUtils.tsx:100-330`, `FriendListItem.tsx:120-180`,
/// `DMWelcomeSection.tsx:100-125`, `useDMListItemHandlers.tsx:280-335`,
/// `RelationshipMenuItems.tsx:110-330`, `BlockedUsersTab.tsx:53-60`).
#[must_use]
pub fn confirm_rule(action: &FriendAction, surface: FriendSurface) -> ConfirmRule {
    match action {
        FriendAction::SendByTag(_) | FriendAction::Send(_) | FriendAction::SetNickname(..) => {
            ConfirmRule::None
        }
        // The friend row asks without a Shift bypass; the welcome and the menus act at once.
        FriendAction::Ignore(_) | FriendAction::Cancel(_) => match surface {
            FriendSurface::FriendsRow => ConfirmRule::Confirm,
            FriendSurface::DmWelcome | FriendSurface::Menu | FriendSurface::BlockedList => {
                ConfirmRule::None
            }
        },
        FriendAction::Accept(_)
        | FriendAction::Remove(_)
        | FriendAction::Block(_)
        | FriendAction::Unblock(_) => ConfirmRule::ConfirmShiftSkips,
    }
}

/// The confirm a relationship action opens, with its user.
fn confirm_of(action: &FriendAction) -> Option<(RelationshipConfirm, Snowflake)> {
    match action {
        FriendAction::Accept(user) => Some((RelationshipConfirm::Accept, *user)),
        FriendAction::Ignore(user) => Some((RelationshipConfirm::Ignore, *user)),
        FriendAction::Cancel(user) => Some((RelationshipConfirm::Cancel, *user)),
        FriendAction::Remove(user) => Some((RelationshipConfirm::Remove, *user)),
        FriendAction::Block(user) => Some((RelationshipConfirm::Block, *user)),
        FriendAction::Unblock(user) => Some((RelationshipConfirm::Unblock, *user)),
        FriendAction::SendByTag(_) | FriendAction::Send(_) | FriendAction::SetNickname(..) => None,
    }
}

/// The action that accepts `confirm`, for the confirm dialog's button: the relationship
/// action re-sent confirmed, or "Leave group" with its "Leave silently" switch. `None` for
/// the confirms of other tasks.
#[must_use]
pub fn confirm_accept(confirm: &Confirm, silent: bool) -> Option<UserAction> {
    match confirm {
        Confirm::Relationship { action, user_id } => {
            let user = *user_id;
            let (action, surface) = match action {
                RelationshipConfirm::Accept => (FriendAction::Accept(user), FriendSurface::Menu),
                // Ignore and Cancel ask only from a friend row.
                RelationshipConfirm::Ignore => {
                    (FriendAction::Ignore(user), FriendSurface::FriendsRow)
                }
                RelationshipConfirm::Cancel => {
                    (FriendAction::Cancel(user), FriendSurface::FriendsRow)
                }
                RelationshipConfirm::Remove => (FriendAction::Remove(user), FriendSurface::Menu),
                RelationshipConfirm::Block => (FriendAction::Block(user), FriendSurface::Menu),
                RelationshipConfirm::Unblock => (FriendAction::Unblock(user), FriendSurface::Menu),
            };
            Some(UserAction::Friend {
                action,
                surface,
                confirmed: true,
            })
        }
        Confirm::LeaveGroup { channel_id } => Some(UserAction::LeaveGroup {
            channel_id: *channel_id,
            silent,
            confirmed: true,
        }),
        _ => None,
    }
}

/// The texts of a confirm dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmText {
    pub title: String,
    pub body: String,
    /// The primary button.
    pub confirm: String,
    /// The secondary button.
    pub cancel: String,
    /// The primary button is drawn in the danger colour.
    pub danger: bool,
    /// A switch of the dialog ("Leave silently").
    pub switch: Option<ConfirmSwitch>,
}

/// A switch of a confirm dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmSwitch {
    pub label: String,
    pub description: String,
}

/// The texts of the relationship confirms (`RelationshipActionUtils.tsx`,
/// `FriendListItem.tsx:120-167`) and of "Leave group" (`useLeaveGroup.tsx`); `None` for
/// the confirms of other tasks.
#[must_use]
pub fn confirm_text(app: &App, confirm: &Confirm) -> Option<ConfirmText> {
    let text = |title: &str, body: String, confirm: &str, danger: bool| ConfirmText {
        title: title.to_owned(),
        body,
        confirm: confirm.to_owned(),
        cancel: "Cancel".to_owned(),
        danger,
        switch: None,
    };
    match confirm {
        Confirm::Relationship { action, user_id } => {
            // `getNickname(user, null)`, except Ignore and Cancel (`getDisplayName`).
            let nickname = friend_name(app, *user_id);
            let display = plain_name(app, *user_id);
            Some(match action {
                RelationshipConfirm::Accept => text(
                    "Accept friend request",
                    format!("Accept the friend request from {nickname}?"),
                    "Accept",
                    false,
                ),
                RelationshipConfirm::Ignore => text(
                    "Ignore friend request",
                    format!("Ignore the friend request from {display}?"),
                    "Ignore",
                    true,
                ),
                RelationshipConfirm::Cancel => text(
                    "Cancel friend request",
                    format!("Cancel your friend request to {display}?"),
                    "Cancel friend request",
                    true,
                ),
                RelationshipConfirm::Remove => text(
                    "Remove friend",
                    format!("Remove {nickname} from your friends?"),
                    "Remove friend",
                    true,
                ),
                RelationshipConfirm::Block => text(
                    "Block user",
                    format!("Block {nickname}? They won't be able to message or friend you."),
                    "Block",
                    true,
                ),
                RelationshipConfirm::Unblock => text(
                    "Unblock user",
                    format!("Unblock {nickname}?"),
                    "Unblock",
                    false,
                ),
            })
        }
        Confirm::LeaveGroup { .. } => Some(ConfirmText {
            switch: Some(ConfirmSwitch {
                label: "Leave silently".to_owned(),
                description: "Skip the system leave notice — nobody gets pinged.".to_owned(),
            }),
            ..text(
                "Leave group",
                "Leave this group? You won't see its messages anymore.".to_owned(),
                "Leave group",
                true,
            )
        }),
        _ => None,
    }
}

/// "Send request" with what was typed: `{username, discriminator}`, or `None` when it is
/// not a tag (`AddFriendForm.tsx` `parseInput` and its `^\d{4}$` check). The text is
/// trimmed; without `#` the discriminator is `"0000"`; on unique-username instances `#0`
/// to `#0000` mean no tag.
#[must_use]
pub fn parse_tag(input: &str, unique_usernames: bool) -> Option<FriendRequestByTag> {
    let input = input.trim();
    let (username, discriminator) = match input.split_once('#') {
        Some((username, rest)) => {
            let zeros = (1..=4).contains(&rest.len()) && rest.bytes().all(|b| b == b'0');
            let discriminator = if unique_usernames && zeros {
                "0000"
            } else {
                rest
            };
            (username, discriminator)
        }
        None => (input, "0000"),
    };
    let valid = !username.is_empty()
        && discriminator.len() == 4
        && discriminator.bytes().all(|b| b.is_ascii_digit());
    valid.then(|| FriendRequestByTag {
        username: username.to_owned(),
        discriminator: discriminator.to_owned(),
    })
}

/// The line under "Add friend" for a refused request (`AddFriendForm.getErrorMessage`,
/// `getSendFriendRequestErrorMessage`): `code` and `message` are the API error's.
#[must_use]
pub fn add_friend_error(
    code: Option<&str>,
    message: Option<&str>,
    unique_usernames: bool,
) -> String {
    match code {
        None => SEND_FAILED_DEFAULT.to_owned(),
        Some(NO_USERS_WITH_TAG) => NO_USER_FOUND.to_owned(),
        Some(DISCRIMINATOR_REQUIRED) => if unique_usernames {
            "Enter a valid username."
        } else {
            "Enter a valid username (Username#0000)."
        }
        .to_owned(),
        // Only this code shows the server's own message.
        Some(NEW_CONVERSATIONS_LIMITED) => send_request_message(code, message),
        Some(_) => send_request_message(code, None),
    }
}

/// `getSendFriendRequestErrorMessage`.
fn send_request_message(code: Option<&str>, message: Option<&str>) -> String {
    if let Some(message) = message.filter(|message| !message.is_empty()) {
        return message.to_owned();
    }
    match code {
        Some(FRIEND_REQUEST_BLOCKED) => "They're not accepting friend requests right now.",
        Some(CANNOT_SEND_TO_BLOCKED_USER) => "Unblock them first to send a friend request.",
        Some(CANNOT_SEND_TO_SELF) => "You can't send a friend request to yourself.",
        Some(ALREADY_FRIENDS) => "You're already friends with this user.",
        Some(UNCLAIMED_CANNOT_SEND) => "Finish signing up to send friend requests.",
        Some(EMAIL_VERIFICATION_REQUIRED) => "Confirm your email before sending friend requests.",
        Some(FRIENDS_DISABLED) => FRIENDS_DISABLED_TEXT,
        _ => SEND_FAILED_DEFAULT,
    }
    .to_owned()
}

/// The error dialog of a failed request (`RelationshipErrorModalUtils.tsx`).
fn request_error(request: Request, code: Option<&str>, message: Option<&str>) -> RelationshipError {
    match request {
        Request::Send(_) | Request::ByTag => {
            let text = match code {
                Some(MAX_FRIENDS) => FRIENDS_LIST_FULL.to_owned(),
                Some(
                    FRIEND_REQUEST_BLOCKED
                    | CANNOT_SEND_TO_BLOCKED_USER
                    | CANNOT_SEND_TO_SELF
                    | ALREADY_FRIENDS
                    | UNCLAIMED_CANNOT_SEND
                    | EMAIL_VERIFICATION_REQUIRED
                    | FRIENDS_DISABLED,
                ) => send_request_message(code, None),
                // `apiMessage || default`.
                _ => send_request_message(None, message),
            };
            RelationshipError::new("Couldn't send friend request", &text)
        }
        Request::Accept(_) => RelationshipError::new(
            "Couldn't accept friend request",
            match code {
                Some(UNKNOWN_USER | FRIEND_REQUEST_BLOCKED) => {
                    "That friend request is no longer available. Refresh and try again."
                }
                Some(UNCLAIMED_CANNOT_ACCEPT) => "Finish signing up to accept friend requests.",
                Some(MAX_FRIENDS) => FRIENDS_LIST_FULL,
                Some(FRIENDS_DISABLED) => FRIENDS_DISABLED_TEXT,
                _ => "Couldn't accept the friend request. Try again.",
            },
        ),
        Request::Ignore(_) => RelationshipError::new(
            "Couldn't ignore friend request",
            "Couldn't ignore the friend request. Try again.",
        ),
        Request::Cancel(_) => RelationshipError::new(
            "Couldn't cancel friend request",
            "Couldn't cancel the friend request. Try again.",
        ),
        Request::Remove(_) => RelationshipError::new(
            "Couldn't remove friend",
            "Couldn't remove this friend. Try again.",
        ),
        Request::Block(_) => RelationshipError::new(
            "Couldn't block user",
            if code == Some(CANNOT_BLOCK_SYSTEM_USER) {
                "This account can't be blocked."
            } else {
                "Couldn't block this user. Try again."
            },
        ),
        Request::Unblock(_) => RelationshipError::new(
            "Couldn't unblock user",
            "Couldn't unblock this user. Try again.",
        ),
        // The nickname modal shows the server's message, else the generic retry.
        Request::Nickname(_) => RelationshipError::new(
            "Couldn't change nickname",
            message
                .filter(|message| !message.is_empty())
                .unwrap_or("Try again in a moment."),
        ),
    }
}

/// The API error's code and message.
fn code_and_message(error: &CoreError) -> (Option<&str>, Option<&str>) {
    match error {
        CoreError::Http { code, message, .. } => (code.as_deref(), Some(message.as_str())),
        _ => (None, None),
    }
}

impl Social {
    /// The relationship with `user`, if there is one.
    #[must_use]
    pub fn relationship(&self, user: Snowflake) -> Option<&Relationship> {
        self.relationships.get(&user)
    }

    /// Whether a new nickname for `user` is on its way to the server: the "Change friend
    /// nickname" modal waits for its answer (`isSubmitting`, #633).
    #[must_use]
    pub fn nickname_saving(&self, user: Snowflake) -> bool {
        self.requests
            .values()
            .any(|request| *request == Request::Nickname(user))
    }

    /// Sees every event of a logged-in store. `confirm` is the store's confirm
    /// (`app.chat.confirm`).
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        session: &Session,
        confirm: &mut Option<Confirm>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::Gateway(event) => match event {
                GatewayEvent::Ready(ready) => self.relationships = by_id(&ready.relationships),
                GatewayEvent::RelationshipAdd(relationship)
                | GatewayEvent::RelationshipUpdate(relationship) => {
                    self.relationships
                        .insert(relationship.id, relationship.clone());
                }
                GatewayEvent::RelationshipRemove { id, .. } => {
                    self.relationships.remove(id);
                }
                _ => {}
            },
            CoreEvent::Api(result) => self.on_result(result),
            CoreEvent::EffectFailed { id, error } => self.on_failure(*id, error, session),
            CoreEvent::User(action) => match action {
                UserAction::Friend {
                    action,
                    surface,
                    confirmed,
                } => self.on_friend(action, *surface, *confirmed, session, confirm, effects),
                UserAction::OpenFriends(tab) => self.friends_tab = *tab,
                UserAction::FriendsSearch(text) => self.search.clone_from(text),
                // The error dialog closes like a confirm.
                UserAction::CloseConfirm => self.error = None,
                _ => {}
            },
            _ => {}
        }
    }

    fn on_friend(
        &mut self,
        action: &FriendAction,
        surface: FriendSurface,
        confirmed: bool,
        session: &Session,
        confirm: &mut Option<Confirm>,
        effects: &mut Effects<'_>,
    ) {
        if let Some((asked, user_id)) = confirm_of(action) {
            if !confirmed && confirm_rule(action, surface) != ConfirmRule::None {
                *confirm = Some(Confirm::Relationship {
                    action: asked,
                    user_id,
                });
                return;
            }
            if matches!(confirm, Some(Confirm::Relationship { user_id: open, .. }) if *open == user_id)
            {
                *confirm = None;
            }
        }
        self.error = None;
        let Some((request, api)) = self.request_for(action, session) else {
            return;
        };
        let id = effects.api(api);
        self.requests.insert(id, request);
    }

    /// The request an action makes, once it no longer asks; `None` when it makes none.
    fn request_for(
        &mut self,
        action: &FriendAction,
        session: &Session,
    ) -> Option<(Request, ApiRequest)> {
        Some(match action {
            FriendAction::SendByTag(text) => {
                if self.add_friend.status == Some(AddFriendStatus::Sending) {
                    return None;
                }
                self.add_friend.input.clone_from(text);
                let Some(tag) = parse_tag(text, session.unique_usernames) else {
                    self.add_friend.status = Some(AddFriendStatus::Error(NO_USER_FOUND.to_owned()));
                    return None;
                };
                self.add_friend.status = Some(AddFriendStatus::Sending);
                (Request::ByTag, ApiRequest::SendFriendRequestByTag(tag))
            }
            FriendAction::Send(user_id) => (
                Request::Send(*user_id),
                ApiRequest::SendFriendRequest { user_id: *user_id },
            ),
            FriendAction::Accept(user_id) => (
                Request::Accept(*user_id),
                ApiRequest::AcceptFriendRequest { user_id: *user_id },
            ),
            FriendAction::Ignore(user_id) => (
                Request::Ignore(*user_id),
                ApiRequest::RemoveRelationship { user_id: *user_id },
            ),
            FriendAction::Cancel(user_id) => (
                Request::Cancel(*user_id),
                ApiRequest::RemoveRelationship { user_id: *user_id },
            ),
            FriendAction::Remove(user_id) => (
                Request::Remove(*user_id),
                ApiRequest::RemoveRelationship { user_id: *user_id },
            ),
            FriendAction::Block(user_id) => (
                Request::Block(*user_id),
                ApiRequest::BlockUser { user_id: *user_id },
            ),
            FriendAction::Unblock(user_id) => (
                Request::Unblock(*user_id),
                ApiRequest::RemoveRelationship { user_id: *user_id },
            ),
            FriendAction::SetNickname(user_id, nickname) => {
                // `PATCH` is for friends only.
                let friend = self
                    .relationship(*user_id)
                    .is_some_and(|r| r.r#type == RelationshipType::Friend);
                if !friend {
                    return None;
                }
                // `data.nick.trim() || null`, at most 32 characters.
                let nickname = nickname
                    .as_deref()
                    .map(str::trim)
                    .filter(|nickname| !nickname.is_empty());
                if nickname
                    .is_some_and(|nickname| nickname.chars().count() > FRIEND_NICKNAME_MAX_CHARS)
                {
                    self.nickname_error = Some(NICKNAME_TOO_LONG.to_owned());
                    return None;
                }
                self.nickname_error = None;
                (
                    Request::Nickname(*user_id),
                    ApiRequest::SetFriendNickname {
                        user_id: *user_id,
                        nickname: nickname.map(str::to_owned),
                    },
                )
            }
        })
    }

    /// The server agreed: the relationship changes now (its event may follow).
    fn on_result(&mut self, result: &ApiResult) {
        match result {
            ApiResult::Relationships(list) => self.relationships = by_id(list),
            ApiResult::FriendRequestSentByTag { .. } => {
                self.done(Request::ByTag);
                self.add_friend.input.clear();
                self.add_friend.status =
                    Some(AddFriendStatus::Sent(FRIEND_REQUEST_SENT.to_owned()));
            }
            ApiResult::FriendRequestSent { user_id } => {
                self.done(Request::Send(*user_id));
                self.relationships.entry(*user_id).or_insert_with(|| {
                    new_relationship(*user_id, RelationshipType::OutgoingRequest)
                });
                self.toast = Some(FRIEND_REQUEST_SENT.to_owned());
            }
            ApiResult::FriendRequestAccepted { user_id } => {
                self.done(Request::Accept(*user_id));
                self.set_type(*user_id, RelationshipType::Friend);
            }
            ApiResult::UserBlocked { user_id } => {
                self.done(Request::Block(*user_id));
                self.set_type(*user_id, RelationshipType::Blocked);
            }
            ApiResult::RelationshipRemoved { user_id } => {
                let user_id = *user_id;
                self.requests.retain(|_, request| {
                    !matches!(
                        request,
                        Request::Ignore(id)
                            | Request::Cancel(id)
                            | Request::Remove(id)
                            | Request::Unblock(id)
                            if *id == user_id
                    )
                });
                self.relationships.remove(&user_id);
            }
            ApiResult::FriendNicknameSet { user_id, nickname } => {
                self.done(Request::Nickname(*user_id));
                if let Some(relationship) = self.relationships.get_mut(user_id) {
                    relationship.nickname.clone_from(nickname);
                }
                self.nicknames_saved += 1;
            }
            _ => {}
        }
    }

    fn done(&mut self, done: Request) {
        self.requests.retain(|_, request| *request != done);
    }

    fn set_type(&mut self, user_id: Snowflake, kind: RelationshipType) {
        self.relationships
            .entry(user_id)
            .and_modify(|relationship| relationship.r#type = kind)
            .or_insert_with(|| new_relationship(user_id, kind));
    }

    fn on_failure(&mut self, id: EffectId, error: &CoreError, session: &Session) {
        let Some(request) = self.requests.remove(&id) else {
            return;
        };
        let (code, message) = code_and_message(error);
        if request == Request::ByTag {
            self.add_friend.status = Some(AddFriendStatus::Error(add_friend_error(
                code,
                message,
                session.unique_usernames,
            )));
        } else {
            self.error = Some(request_error(request, code, message));
        }
    }

    /// Forgets everything, when the account logs out.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}

fn new_relationship(id: Snowflake, kind: RelationshipType) -> Relationship {
    Relationship {
        id,
        r#type: kind,
        user: None,
        nickname: None,
        since: None,
        share_voice_activity: false,
        friend_shares_voice_activity: false,
    }
}

fn by_id(list: &[Relationship]) -> HashMap<Snowflake, Relationship> {
    list.iter()
        .map(|relationship| (relationship.id, relationship.clone()))
        .collect()
}

// Selectors.

/// The user behind a relationship: the user store's, else the one the relationship
/// carries; `None` for a user never seen (the original draws no row then).
fn user_of(app: &App, user_id: Snowflake) -> Option<&UserPartial> {
    app.users.get(user_id).or_else(|| {
        app.social
            .relationship(user_id)
            .and_then(|relationship| relationship.user.as_ref())
    })
}

/// `user.displayName`: the global name, else the username.
fn display_of(user: &UserPartial) -> String {
    user.global_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&user.username)
        .to_owned()
}

/// `getDisplayName(user)`; the id when the user was never seen.
fn plain_name(app: &App, user_id: Snowflake) -> String {
    user_of(app, user_id).map_or_else(|| user_id.to_string(), display_of)
}

/// The nickname the user gave this friend, if any (`resolveRelationshipNickname`).
#[must_use]
pub fn friend_nickname(app: &App, user_id: Snowflake) -> Option<&str> {
    app.social
        .relationship(user_id)
        .and_then(|relationship| relationship.nickname.as_deref())
        .filter(|nickname| !nickname.is_empty())
}

/// `getNickname(user, null)`: the nickname given to the friend, else the display name.
#[must_use]
pub fn friend_name(app: &App, user_id: Snowflake) -> String {
    friend_nickname(app, user_id).map_or_else(|| plain_name(app, user_id), str::to_owned)
}

/// The friends page (`DMFriendsView.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendsPageModel {
    /// "My friends".
    pub title: &'static str,
    pub tab: FriendsTab,
    /// Online, All, Pending, Add friend.
    pub tabs: Vec<FriendsTabModel>,
    /// The Pending tab's badge: the incoming requests, when there are any.
    pub pending_badge: Option<u32>,
    /// The search field's placeholder; `None` on "Add friend", which has no search.
    pub search_placeholder: Option<String>,
    /// What is typed in the search field.
    pub search: String,
    /// "{title} — {count}" sections; empty when [`FriendsPageModel::empty`] is set.
    pub sections: Vec<FriendSection>,
    pub empty: Option<EmptyState>,
    /// The "Add friend" form, on that tab.
    pub add_friend: Option<AddFriendModel>,
}

/// A tab of the friends page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendsTabModel {
    pub tab: FriendsTab,
    pub label: String,
    pub badge: Option<u32>,
    /// "Add friend" is drawn as a primary button.
    pub primary: bool,
    pub selected: bool,
}

/// One section of the friends page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendSection {
    pub title: String,
    pub count: usize,
    pub rows: Vec<FriendRowModel>,
}

/// One row (`FriendListItem.tsx`): a click opens the profile, a right click the user menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendRowModel {
    pub user: Snowflake,
    /// `getNickname(user, null)`.
    pub name: String,
    /// `user.tag`.
    pub tag: String,
    pub avatar: Avatar,
    pub status: UserStatus,
    pub subtext: FriendSubtext,
    pub buttons: Vec<FriendButton>,
}

/// The line under a row's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FriendSubtext {
    /// A friend's custom status.
    CustomStatus(CustomStatusView),
    /// "Incoming friend request", "Friend request sent" or the status label.
    Text(String),
}

/// A button of a friend row, of the DM welcome or of the blocked users.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendButton {
    pub kind: FriendButtonKind,
    pub label: String,
    pub user_id: Snowflake,
    pub surface: FriendSurface,
    /// Drawn as a secondary button (the DM welcome's Ignore, Cancel, Remove).
    pub secondary: bool,
}

/// What a [`FriendButton`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FriendButtonKind {
    /// "Send message": open the DM.
    SendMessage,
    /// "More": opens [`friend_more_menu`].
    More,
    /// "Send friend request".
    SendRequest,
    Accept,
    Ignore,
    Cancel,
    /// "Remove friend".
    Remove,
    Unblock,
}

impl FriendButton {
    fn new(
        kind: FriendButtonKind,
        label: &str,
        user_id: Snowflake,
        surface: FriendSurface,
        secondary: bool,
    ) -> Self {
        Self {
            kind,
            label: label.to_owned(),
            user_id,
            surface,
            secondary,
        }
    }

    /// The action a click sends, `shift` held or not: Shift sends it confirmed only where
    /// [`confirm_rule`] lets it skip the confirm. `None` for "More", which opens a menu.
    #[must_use]
    pub fn action(&self, shift: bool) -> Option<UserAction> {
        let user = self.user_id;
        let action = match self.kind {
            FriendButtonKind::More => return None,
            FriendButtonKind::SendMessage => {
                return Some(UserAction::MessageUser {
                    user_id: user,
                    confirmed: false,
                });
            }
            FriendButtonKind::SendRequest => FriendAction::Send(user),
            FriendButtonKind::Accept => FriendAction::Accept(user),
            FriendButtonKind::Ignore => FriendAction::Ignore(user),
            FriendButtonKind::Cancel => FriendAction::Cancel(user),
            FriendButtonKind::Remove => FriendAction::Remove(user),
            FriendButtonKind::Unblock => FriendAction::Unblock(user),
        };
        let confirmed =
            shift && confirm_rule(&action, self.surface) == ConfirmRule::ConfirmShiftSkips;
        Some(UserAction::Friend {
            action,
            surface: self.surface,
            confirmed,
        })
    }
}

/// An empty list's title and text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmptyState {
    pub title: String,
    pub body: String,
}

impl EmptyState {
    fn new(title: &str, body: &str) -> Self {
        Self {
            title: title.to_owned(),
            body: body.to_owned(),
        }
    }
}

/// The "Add friend" tab (`AddFriendView.tsx`, `AddFriendForm.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddFriendModel {
    pub title: String,
    pub description: String,
    /// `Username#0000`, or `Username` on unique-username instances.
    pub placeholder: String,
    pub button: String,
    /// The line under the field.
    pub status: Option<AddFriendStatus>,
}

/// How many friend requests wait for the user's answer (`pendingCount`: the incoming
/// requests): the badge of the "Pending" tab and of the DM list's "Friends" entry (#633).
#[must_use]
pub fn pending_requests(app: &App) -> u32 {
    let incoming = app
        .social
        .relationships
        .values()
        .filter(|relationship| relationship.r#type == RelationshipType::IncomingRequest)
        .count();
    u32::try_from(incoming).unwrap_or(u32::MAX)
}

/// The friends page as it is now: its tab, the search, the sections and the empty state.
#[must_use]
pub fn friends_page(app: &App) -> FriendsPageModel {
    let social = &app.social;
    let tab = social.friends_tab;
    let count = |kind: RelationshipType| {
        social
            .relationships
            .values()
            .filter(|relationship| relationship.r#type == kind)
            .count()
    };
    let incoming = pending_requests(app);
    let pending_badge = (incoming > 0).then_some(incoming);
    let tabs = [
        (FriendsTab::Online, "Online"),
        (FriendsTab::All, "All"),
        (FriendsTab::Pending, "Pending"),
        (FriendsTab::AddFriend, "Add friend"),
    ]
    .into_iter()
    .map(|(each, label)| FriendsTabModel {
        tab: each,
        label: label.to_owned(),
        badge: if each == FriendsTab::Pending {
            pending_badge
        } else {
            None
        },
        primary: each == FriendsTab::AddFriend,
        selected: each == tab,
    })
    .collect();
    let search_placeholder = match tab {
        FriendsTab::Online => Some("Search online friends"),
        FriendsTab::All => Some("Search friends"),
        FriendsTab::Pending => Some("Search pending requests"),
        FriendsTab::AddFriend => None,
    }
    .map(str::to_owned);

    let query = social.search.trim().to_lowercase();
    // A case-insensitive substring of `"{nickname} {username}"`.
    let matches = |user: Snowflake| {
        query.is_empty() || {
            let username = user_of(app, user).map_or("", |user| user.username.as_str());
            format!("{} {username}", friend_name(app, user))
                .to_lowercase()
                .contains(&query)
        }
    };
    let rows_of = |kind: RelationshipType| {
        let mut rows: Vec<FriendRowModel> = social
            .relationships
            .values()
            .filter(|relationship| relationship.r#type == kind && matches(relationship.id))
            .filter_map(|relationship| friend_row(app, relationship.id, kind))
            .collect();
        rows.sort_by(|a, b| by_name(&a.name, a.user, &b.name, b.user));
        rows
    };
    let section = |title: &str, rows: Vec<FriendRowModel>| FriendSection {
        title: title.to_owned(),
        count: rows.len(),
        rows,
    };

    let mut sections = Vec::new();
    let mut empty = None;
    match tab {
        FriendsTab::Online | FriendsTab::All => {
            let online_only = tab == FriendsTab::Online;
            let online = social.relationships.values().any(|relationship| {
                relationship.r#type == RelationshipType::Friend
                    && !is_offline(&crate::selectors::members::status_of(app, relationship.id))
            });
            let rows: Vec<FriendRowModel> = rows_of(RelationshipType::Friend)
                .into_iter()
                .filter(|row| !online_only || !is_offline(&row.status))
                .collect();
            if count(RelationshipType::Friend) == 0 {
                empty = Some(EmptyState::new(
                    "This friends list needs more power",
                    "Where we're going, we need more friends.",
                ));
            } else if online_only && !online && query.is_empty() {
                empty = Some(EmptyState::new(
                    "Your friends are stuck in another timeline",
                    "When they come online, they'll appear right here.",
                ));
            } else if !query.is_empty() && rows.is_empty() {
                empty = Some(EmptyState::new(
                    "No friends match that search",
                    "Try another name or check your spelling.",
                ));
            } else {
                let title = if online_only { "Online" } else { "All friends" };
                sections.push(section(title, rows));
            }
        }
        FriendsTab::Pending => {
            let incoming = rows_of(RelationshipType::IncomingRequest);
            let outgoing = rows_of(RelationshipType::OutgoingRequest);
            let pending =
                count(RelationshipType::IncomingRequest) + count(RelationshipType::OutgoingRequest);
            if pending == 0 {
                empty = Some(EmptyState::new(
                    "No pending requests",
                    "Pending friend requests show up here.",
                ));
            } else if !query.is_empty() && incoming.is_empty() && outgoing.is_empty() {
                empty = Some(EmptyState::new(
                    "No pending requests match that search",
                    "Try a different name.",
                ));
            } else {
                if !incoming.is_empty() {
                    sections.push(section("Incoming friend requests", incoming));
                }
                if !outgoing.is_empty() {
                    sections.push(section("Outgoing friend requests", outgoing));
                }
            }
        }
        FriendsTab::AddFriend => {}
    }

    let add_friend = (tab == FriendsTab::AddFriend).then(|| AddFriendModel {
        title: "Add friend".to_owned(),
        description: "You can add friends with their username.".to_owned(),
        placeholder: if app.session.unique_usernames {
            "Username"
        } else {
            "Username#0000"
        }
        .to_owned(),
        button: "Send request".to_owned(),
        status: social.add_friend.status.clone(),
    });

    FriendsPageModel {
        title: "My friends",
        tab,
        tabs,
        pending_badge,
        search_placeholder,
        search: social.search.clone(),
        sections,
        empty,
        add_friend,
    }
}

/// `localeCompare` of the names, approximated by their lower case; ties by id.
fn by_name(a: &str, a_id: Snowflake, b: &str, b_id: Snowflake) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
        .then_with(|| a_id.cmp(&b_id))
}

/// `isOfflineStatus`.
fn is_offline(status: &UserStatus) -> bool {
    matches!(status, UserStatus::Offline | UserStatus::Invisible)
}

fn avatar_of(app: &App, user: &UserPartial) -> Avatar {
    match &app.session.endpoints {
        Some(endpoints) => user_avatar(endpoints, user, FRIEND_AVATAR_SIZE),
        None => Avatar::Default(default_avatar_index(user.id)),
    }
}

fn friend_row(app: &App, user_id: Snowflake, kind: RelationshipType) -> Option<FriendRowModel> {
    let user = user_of(app, user_id)?;
    let status = crate::selectors::members::status_of(app, user_id);
    let surface = FriendSurface::FriendsRow;
    let button = |kind, label: &str| FriendButton::new(kind, label, user_id, surface, false);
    let (subtext, buttons) = match kind {
        RelationshipType::IncomingRequest => (
            FriendSubtext::Text(INCOMING_FRIEND_REQUEST.to_owned()),
            vec![
                button(FriendButtonKind::Accept, "Accept"),
                button(FriendButtonKind::Ignore, "Ignore"),
            ],
        ),
        RelationshipType::OutgoingRequest => (
            FriendSubtext::Text(FRIEND_REQUEST_SENT.to_owned()),
            vec![button(FriendButtonKind::Cancel, "Cancel")],
        ),
        _ => (
            // Only a friend's custom status is shown (`usePresenceCustomStatus` is enabled
            // for friends).
            crate::presence::custom_status(app, user_id).map_or_else(
                || FriendSubtext::Text(crate::presence::status_label(&status).to_owned()),
                FriendSubtext::CustomStatus,
            ),
            vec![
                button(FriendButtonKind::SendMessage, "Send message"),
                button(FriendButtonKind::More, "More"),
            ],
        ),
    };
    Some(FriendRowModel {
        user: user_id,
        name: friend_name(app, user_id),
        tag: crate::selectors::profile::user_tag(user, app.session.unique_usernames),
        avatar: avatar_of(app, user),
        status,
        subtext,
        buttons,
    })
}

/// The "More" menu of a friend row (`FriendListItem.tsx` `handleContextMenuClick`):
/// "Start voice call" (when the DM with them is known), then "Remove friend" (asks first,
/// Shift skips it). "Start video call" is added after "Start voice call" by `flaxative-ui`'s
/// `friends::more_menu` (Camera plan, Task 14).
#[must_use]
pub fn friend_more_menu(app: &App, user_id: Snowflake) -> MenuModel {
    let dm = app.channels.by_id.values().find(|channel| {
        channel.guild_id.is_none()
            && channel.r#type == ChannelType::Dm
            && channel.recipients.iter().any(|user| user.id == user_id)
    });
    let calls = dm
        .map(|dm| {
            MenuItem::action(
                "start-voice-call",
                "Start voice call",
                UserAction::StartCall(dm.id),
            )
        })
        .into_iter()
        .collect();
    let remove = MenuItem::action(
        "remove-friend",
        "Remove friend",
        UserAction::Friend {
            action: FriendAction::Remove(user_id),
            surface: FriendSurface::Menu,
            confirmed: false,
        },
    )
    .with_danger();
    MenuModel {
        groups: vec![calls, vec![remove]],
    }
}

/// The buttons of a DM's welcome section for its user (`DMWelcomeSection.tsx:130-205`):
/// none → "Send friend request"; incoming → "Accept" and "Ignore"; outgoing → "Cancel
/// friend request"; friend → "Remove friend"; blocked, a bot → none.
#[must_use]
pub fn welcome_buttons(app: &App, user_id: Snowflake, bot: bool) -> Vec<FriendButton> {
    if bot {
        return Vec::new();
    }
    let surface = FriendSurface::DmWelcome;
    let button =
        |kind, label: &str, secondary| FriendButton::new(kind, label, user_id, surface, secondary);
    match relationship(app, user_id).map(|relationship| relationship.r#type) {
        None => vec![button(
            FriendButtonKind::SendRequest,
            "Send friend request",
            false,
        )],
        Some(RelationshipType::IncomingRequest) => vec![
            button(FriendButtonKind::Accept, "Accept", false),
            button(FriendButtonKind::Ignore, "Ignore", true),
        ],
        Some(RelationshipType::OutgoingRequest) => vec![button(
            FriendButtonKind::Cancel,
            "Cancel friend request",
            true,
        )],
        Some(RelationshipType::Friend) => {
            vec![button(FriendButtonKind::Remove, "Remove friend", true)]
        }
        Some(RelationshipType::Blocked | RelationshipType::Unknown(_)) => Vec::new(),
    }
}

/// Settings → Account → "Blocked users" (`BlockedUsersTab.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedUsersModel {
    /// "Blocked users".
    pub title: &'static str,
    /// By name; users never seen are left out.
    pub rows: Vec<BlockedUserRow>,
    /// "No blocked users" when there are none.
    pub empty: Option<EmptyState>,
}

/// A blocked user: a click on the avatar opens the profile; the "More" menu has View
/// profile, Copy username, Copy user ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedUserRow {
    pub user: Snowflake,
    /// `getNickname(user, null)`.
    pub name: String,
    pub tag: String,
    pub avatar: Avatar,
    pub status: UserStatus,
    /// "Unblock": asks first, Shift skips it.
    pub unblock: FriendButton,
}

/// The blocked users, by name.
#[must_use]
pub fn blocked_users(app: &App) -> BlockedUsersModel {
    let mut rows: Vec<BlockedUserRow> = app
        .social
        .relationships
        .values()
        .filter(|relationship| relationship.r#type == RelationshipType::Blocked)
        .filter_map(|relationship| {
            let user = user_of(app, relationship.id)?;
            Some(BlockedUserRow {
                user: user.id,
                name: friend_name(app, user.id),
                tag: crate::selectors::profile::user_tag(user, app.session.unique_usernames),
                avatar: avatar_of(app, user),
                status: crate::selectors::members::status_of(app, user.id),
                unblock: FriendButton::new(
                    FriendButtonKind::Unblock,
                    "Unblock",
                    user.id,
                    FriendSurface::BlockedList,
                    false,
                ),
            })
        })
        .collect();
    rows.sort_by(|a, b| by_name(&a.name, a.user, &b.name, b.user));
    let empty = rows
        .is_empty()
        .then(|| EmptyState::new("No blocked users", "You haven't blocked anyone yet."));
    BlockedUsersModel {
        title: "Blocked users",
        rows,
        empty,
    }
}
