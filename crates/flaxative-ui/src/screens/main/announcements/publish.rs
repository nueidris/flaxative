//! "Publish" (crosspost) of an announcement message (`fork:fluxer_app/src/features/channel/components/MessageActionBar.tsx:640-652`,
//! `ui/action_menu/MessageContextMenu.tsx:584-591`, `MessageActionUtils.tsx:512-527`,
//! `messaging/components/modals/MessageCrosspostConfirmModal.tsx`).
//!
//! Whether the user may publish is the store's
//! ([`announcement_actions`](flaxative_core::selectors::announcement_actions), the original's
//! `canCrosspostMessage`); [`actions`] puts its item into the store's
//! [`message_actions`](flaxative_core::selectors::message_actions) where the original has it:
//! in the hover bar after Forward, before the closing Delete or More ("Published", disabled,
//! once the message went out), in the context menu's interaction group after Create thread
//! (only while unpublished). A click asks with the confirm whose strings are here; Shift skips it.

use flaxative_core::App;
use flaxative_core::chat::{ActionsModel, MenuGroup, MenuItem, MessageAction};
use flaxative_core::selectors::{announcement_actions, message_actions};
use fluxer_proto::Snowflake;

/// `PUBLISH_DESCRIPTOR` (`MessageActionBar.tsx`), `PUBLISH_MESSAGE_DESCRIPTOR`
/// (`MessageActionMenu.tsx`).
pub const PUBLISH: &str = "Publish";
/// `PUBLISHED_DESCRIPTOR`: the disabled item of a published message.
pub const PUBLISHED: &str = "Published";
/// `PUBLISH_MESSAGE_TITLE_DESCRIPTOR`.
pub const CONFIRM_TITLE: &str = "Publish this message?";
/// `PUBLISH_MESSAGE_DESCRIPTION_DESCRIPTOR`.
pub const CONFIRM_BODY: &str = "Every community that follows this channel gets a copy. If you \
                                edit or delete it later, the copies change too.";
/// The confirm's button (`PUBLISH_DESCRIPTOR` of the modal).
pub const CONFIRM_PRIMARY: &str = "Publish";

/// The items of the interaction group of the context menu.
const INTERACTION: [MessageAction; 4] = [
    MessageAction::Edit,
    MessageAction::Reply,
    MessageAction::Forward,
    MessageAction::CreateThread,
];

/// The store's [`message_actions`] of `message_id` with "Publish" / "Published" where the
/// original has them.
#[must_use]
pub fn actions(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    shift: bool,
) -> ActionsModel {
    let mut model = message_actions(app, channel_id, message_id, shift);
    let Some(item) = announcement_actions(app, channel_id, message_id)
        .into_iter()
        .next()
    else {
        return model;
    };
    let at = model
        .bar
        .iter()
        .position(|entry| matches!(entry.action, MessageAction::Delete | MessageAction::More))
        .unwrap_or(model.bar.len());
    model.bar.insert(at, item);
    // The menu: only "Publish", last of the interaction group.
    if item.action == MessageAction::Publish {
        let menu_item = MenuItem {
            action: item.action,
            enabled: item.enabled,
            reason: item.reason,
            danger: false,
        };
        match model.menu.iter_mut().find(|group| {
            group
                .items
                .iter()
                .any(|entry| INTERACTION.contains(&entry.action))
        }) {
            Some(group) => group.items.push(menu_item),
            None => {
                let at = usize::from(!model.menu.is_empty());
                model.menu.insert(
                    at,
                    MenuGroup {
                        items: vec![menu_item],
                    },
                );
            }
        }
    }
    model
}
