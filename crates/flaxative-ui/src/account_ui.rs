//! [`AccountUi`]: the part of the view-local state ([`crate::Local`]) that belongs to one
//! account (multi-instance spec §5.4, plan Task 19).
//!
//! Everything here is keyed by a channel, guild, message or user id, or is about one of them
//! (a menu, a modal, a draft that is not yet in the store, the account's own status and the
//! confirms it answers). Two accounts can have the same
//! ids (two logins on one instance, or two instances that share snowflakes), so this state
//! never follows the window from one account to another: while an account is not shown, the
//! shell keeps its `AccountUi` aside under its key, and gives it back when that account is
//! shown again. An account seen for the first time starts with the default.
//!
//! What stays in `Local` is the window's: the call and its menus (one call for the whole
//! client), the images, the expression picker, the settings screen, the login form, the
//! quick switcher, the identity check, the voice keys.

use fluxer_proto::Snowflake;

use crate::screens::{entity_settings, main};

/// Inline Favorite category draft, retained only in the account that owns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FavoriteCategoryDraft {
    pub category_id: Option<String>,
    pub value: String,
}

/// The view-local state of one account. See the [module](self).
#[derive(Clone, Debug, Default)]
pub struct AccountUi {
    /// The Favorites workspace is selected for this account, independently of its routed guild.
    pub favorites_open: bool,
    /// An open Favorite category name editor.
    pub favorite_category_draft: Option<FavoriteCategoryDraft>,
    /// The message view: the composer's text box, revealed spoilers, parsed messages, and
    /// where the list was when the account was last shown.
    pub messages: main::messages::State,
    /// The thread side panel (its width and message view) and the create pane.
    pub threads: main::threads::State,
    /// The open channel, category, guild, user or DM menu, the copy rows' toast (Daily use
    /// 29) and the "Change friend nickname" modal (Daily use 31).
    pub menus: main::menus::State,
    /// The DM modals: the "Select friends" search, the group settings being edited, the
    /// personal notes' menu and purge confirm.
    pub dms: main::dms::State,
    /// The forum view: the open guidelines, popout, post menu and "Edit tags" modal, the
    /// list's scroll position, Shift and the toast (Text chat 45).
    pub forum: main::forum::State,
    /// The friends page: what is typed into "Add friend", the open "More" menu, whether it
    /// was opened over a DM (Daily use 33).
    pub friends: main::friends::State,
    /// The members page's open menu and date range modal (Server administration 28).
    pub members_page: main::members_page::State,
    /// The search bar's suggestions popout and the results panel's open menu.
    pub search: main::search::State,
    /// The full profile modal's note draft, and whether Shift alone is held (a click on a
    /// user mentions them; Daily use 38).
    pub profile_modal: main::profile_modal::State,
    /// The invite modal's view, search and settings (Daily use 34b).
    pub invite: main::modals::invite::State,
    /// "Add to saved media", while it is open (Daily use 37a).
    pub saved_media: Option<main::modals::add_saved_media::State>,
    /// The community settings: the Overview's image picks, crop step and Advanced group
    /// (Server administration 23).
    pub guild_settings: entity_settings::guild::State,
    /// The channel settings' Permissions tab: its row menu, its popout, its list or the
    /// tabs (Server administration 31).
    pub channel_settings: entity_settings::channel::State,
    /// The name typed in "Duplicate channel" (Server administration 29).
    pub duplicate_channel: main::modals::duplicate_channel::State,
    /// "Join this voice channel?" is open for this channel (Settings plan Task 20).
    pub voice_join_confirm: Option<(Option<Snowflake>, Snowflake)>,
    /// An explicitly opened voice-channel text chat, without a voice connection.
    pub voice_chat_preview: Option<Snowflake>,
    /// The DM whose call "Confirm before starting calls" is asking about (Settings plan
    /// Task 19).
    pub call_confirm: Option<Snowflake>,
    /// The leave confirm's "Leave silently" switch (Daily use 33): it answers this account's
    /// confirm.
    pub leave: main::modals::leave::State,
    /// The guild rail's add button menu and the new community's icon preview (Daily use
    /// 34b): the community is created on this account's instance.
    pub add_guild: main::modals::add_guild::State,
    /// The status popout's anchor and unfolded menus, and the custom status modal's draft
    /// (Daily use 32): this account's own status (review of PR #1378).
    pub status: main::status_popout::State,
    /// "Edit community profile" and its picker's draft (member cosmetics plan Task 30).
    pub community_profile: main::modals::community_profile::State,
    /// The open tag card and the chip it opened from (community tags, #1530).
    pub tag_card: Option<main::tag_card::State>,
    /// The voice message modal's view state (voice messages spec §5.2).
    pub voice_note: crate::screens::main::voice_note::State,
}

impl AccountUi {
    /// The account leaves the screen: its message lists remember where they are, so that
    /// they come back there when it is shown again
    /// ([`ScrollMemory::park`](crate::widgets::message_list::ScrollMemory::park)).
    pub(crate) fn park(&self) {
        self.messages.park_scroll();
        self.threads.park_scroll();
    }
}
