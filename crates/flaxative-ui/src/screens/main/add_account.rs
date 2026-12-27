//! Adding an account (multi-instance spec §6.3, plan Task 21): the existing login screen in
//! the content area, run on the account being added (`ClientSnapshot::adding`), with "Back";
//! the guild rail stays beside it, live.
//!
//! - The instance field shows the instance the account is added on: the front account's,
//!   which `flaxative-core` gives the account being added (`ClientAction::StartAdding`).
//! - Login, the TOTP step, the captcha, the instance checks and "Need an account?" (the
//!   registration form, #1349) are today's flow, on that account.
//! - "Back" gives the adding up (`ClientAction::CancelAdding`): the front account shows
//!   again, nothing is stored for the half-made login.
//! - The rail beside it is the listed accounts' (`rail_model`, plan Task 20). A press in it
//!   gives the adding up, then is done in the group pressed as a press there would be once
//!   the adding is gone (`UiMessage::LeaveAdding`): in the front account's group it is that
//!   account's (never the one being added), in another group that account comes to the
//!   front first; the guild or DM pressed opens there, the "+" dialog and the menus open
//!   there once it shows. Hovers change nothing, and "Add an account" keeps this screen.
//!
//! With no account listed yet (the first start, the last account removed) there is nothing
//! to go back to: the window shows today's login screen on its own.

use flaxative_core::{AccountKey, App, ClientAction};

use super::{Message, RailModel, guild_rail};
use crate::Element;
use crate::app::Local;
use crate::message::UiMessage;
use crate::screens::login;

/// Draws the account being added, `adding`: its login screen with "Back", the rail `rail`
/// (the listed accounts', `rail_model`) beside it. `local` is the window's view-local state: the login
/// form (`Local::login`) and the rail's images (`Local::media`).
pub fn view<'a>(adding: &'a App, local: &'a Local, rail: &RailModel) -> Element<'a, UiMessage> {
    let login = login::view_with(
        &login::model(adding),
        &login::register::model(adding, login::today(adding)),
        &local.login,
        login::Options {
            back: true,
            remove: false,
        },
    )
    .map(|message| match message {
        login::Message::Leave => UiMessage::Client(ClientAction::CancelAdding),
        message => UiMessage::Login(message),
    });
    let front = rail.front().map(|group| group.key);
    let rail = guild_rail::view(rail, &local.media, false, None, true, false)
        .map(move |message| rail_press(front, message));
    guild_rail::beside(rail, login)
}

/// What a press in the rail beside the account being added does (see the [module](self)).
/// `front` is the account of the rail's front group, whose messages come unwrapped; another
/// group's come as [`Message::InAccount`].
fn rail_press(front: Option<AccountKey>, message: Message) -> UiMessage {
    let (key, message) = match message {
        // Already adding: the shell keeps this screen ([`crate::app`]).
        Message::AddAccount => return UiMessage::Main(Message::AddAccount),
        // A group's label collapses or expands it (#1576): the adding goes on.
        collapse @ (Message::SetRailCollapsed { .. } | Message::ToggleGuildFolder(..)) => {
            return UiMessage::Main(collapse);
        }
        Message::InAccount(key, message) => (Some(key), *message),
        message => (front, message),
    };
    match message {
        // The pointer over an account that is not shown changes nothing (`Shell::in_account`
        // drops it), and nothing reaches the account being added.
        hover @ (Message::Hover(_) | Message::Unhover(_)) => UiMessage::Main(Message::InAccount(
            key.unwrap_or(AccountKey::FIRST),
            Box::new(hover),
        )),
        message => UiMessage::LeaveAdding {
            then: key.map(|key| (key, message)),
        },
    }
}
