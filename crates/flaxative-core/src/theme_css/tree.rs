//! The parts of the client a theme can select: one entry for each element of the original's
//! page that has a native counterpart, with the names themes know it by.
//!
//! A class is the module class without its build hash (`GuildNavbar.module__…Container_`),
//! which is how themes have to write it. Parents follow the original's nesting, with the
//! elements between two parts left out, so `>` means "directly inside, as far as declared".

use std::borrow::Cow;

/// What can be true of an element for a while.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct States(u16);

impl States {
    pub const NONE: Self = Self(0);
    pub const HOVER: Self = Self(1);
    pub const ACTIVE: Self = Self(1 << 1);
    pub const FOCUS: Self = Self(1 << 2);
    /// Something inside has the focus.
    pub const FOCUS_WITHIN: Self = Self(1 << 3);
    pub const DISABLED: Self = Self(1 << 4);
    pub const SELECTED: Self = Self(1 << 5);
    pub const ONLINE: Self = Self(1 << 6);
    pub const IDLE: Self = Self(1 << 7);
    pub const DND: Self = Self(1 << 8);
    pub const OFFLINE: Self = Self(1 << 9);

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    #[must_use]
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// The states the elements around this one have because of it.
    const fn outside(self) -> Self {
        let mut outside = Self(self.0 & (Self::HOVER.0 | Self::ACTIVE.0 | Self::FOCUS_WITHIN.0));
        if self.intersects(Self::FOCUS) {
            outside = outside.union(Self::FOCUS_WITHIN);
        }
        outside
    }
}

/// How a state shows in the original's markup.
#[derive(Debug, Clone, Copy)]
enum Mark {
    Class(&'static str),
    Attribute(&'static str, &'static str),
}

struct Node {
    parent: Option<Part>,
    tag: &'static str,
    classes: &'static str,
    flx: &'static str,
    marks: &'static [(States, Mark)],
}

macro_rules! parts {
    ($($(#[$doc:meta])* $name:ident in $parent:tt, $tag:literal, $classes:literal, $flx:literal $(, $marks:expr)?;)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Part { $($(#[$doc])* $name),+ }

        impl Part {
            pub const ALL: &'static [Self] = &[$(Self::$name),+];

            const fn node(self) -> Node {
                match self {
                    $(Self::$name => Node {
                        parent: parts!(@parent $parent),
                        tag: $tag,
                        classes: $classes,
                        flx: $flx,
                        marks: parts!(@marks $($marks)?),
                    }),+
                }
            }
        }
    };
    (@parent _) => { None };
    (@parent $parent:ident) => { Some(Part::$parent) };
    (@marks) => { &[] };
    (@marks $marks:expr) => { const { $marks } };
}

const fn selected(class: &'static str) -> (States, Mark) {
    (States::SELECTED, Mark::Class(class))
}

const PRESENCE: &[(States, Mark)] = &[
    (States::ONLINE, Mark::Attribute("data-flx-status", "online")),
    (States::IDLE, Mark::Attribute("data-flx-status", "idle")),
    (States::DND, Mark::Attribute("data-flx-status", "dnd")),
    (
        States::OFFLINE,
        Mark::Attribute("data-flx-status", "offline"),
    ),
];

parts! {
    Html in _, "html", "", "";
    Body in Html, "body", "", "";
    App in Body, "div", "App.module__appContainer_", "";
    TitleBar in App, "div", "", "app.native-titlebar.titlebar";
    AppLayout in App, "div", "AppLayout.module__appLayout_", "";
    GuildsLayout in AppLayout, "div", "GuildsLayout.module__guildsLayoutContainer_", "";
    /// The panel of the community rail.
    GuildRail in GuildsLayout, "div", "GuildsLayout.module__guildListScrollerWrapper_",
        "app.guilds-layout.guild-list.guild-list-scroller-wrapper";
    GuildRailScroll in GuildRail, "div", "GuildsLayout.module__guildListScrollContainer_", "";
    GuildRailContent in GuildRailScroll, "div", "", "app.guilds-layout.guild-list.guild-list-content";
    GuildsContent in GuildsLayout, "div", "GuildsLayout.module__contentContainer_", "";
    GuildsContentInner in GuildsContent, "div", "GuildsLayout.module__contentInner_", "";
    /// The panel of the user's own name and voice buttons.
    UserArea in GuildsLayout, "div", "", "app.guilds-layout.user-area-wrapper";
    UserAreaInner in UserArea, "div", "UserArea.module__userAreaInnerWrapper_", "";
    UserAreaSeparator in UserAreaInner, "div", "UserArea.module__separator_", "";

    Frame in GuildsContentInner, "div", "OutlineFrame.module__frame_ OutlineFrame.module__frameShowTop_", "";
    FrameDivider in Frame, "div", "OutlineFrame.module__divider_", "";
    GuildLayout in Frame, "div", "GuildLayout.module__guildLayoutContainer_", "";
    GuildLayoutContent in GuildLayout, "div", "GuildLayout.module__guildLayoutContent_", "";
    GuildMain in GuildLayoutContent, "div", "GuildLayout.module__guildMainContent_", "";
    GuildUnavailable in GuildMain, "div", "GuildLayout.module__guildUnavailableContainer_", "";
    /// The panel of the channel list.
    GuildNavbar in GuildLayoutContent, "div", "GuildNavbar.module__guildNavbarContainer_", "";
    GuildHeader in GuildNavbar, "div", "GuildHeader.module__headerContainer_", "";
    ChannelList in GuildNavbar, "div", "ChannelListContent.module__channelListScroller_", "";

    DmLayout in Frame, "div", "", "channel.direct-message.dm-layout.dm-layout-container";
    DmListColumn in DmLayout, "div", "", "channel.direct-message.dm-layout.dm-list-column--2";
    /// The panel of the direct message list.
    DmList in DmListColumn, "div", "DMList.module__dmListContainer_",
        "channel.direct-message.dm-list.dm-list-container";
    DmListScroll in DmList, "div", "", "channel.direct-message.dm-list.desktop-scroller";
    // The current official client uses DirectMessageList, not the old DMList module.
    // Suffix-only selectors remain valid; obsolete qualified row selectors must not tint it.
    DmItem in DmListScroll, "div", "DirectMessageList.module__dmItem_", "",
        &[selected("DirectMessageList.module__dmItemSelected_")];

    ChannelLayout in GuildMain, "div", "ChannelLayout.module__channelLayoutContainer_", "";
    ChannelGrid in ChannelLayout, "div", "ChannelIndexPage.module__channelGrid_", "";
    /// The panel of the channel's name and buttons.
    ChannelHeader in ChannelLayout, "div", "ChannelHeader.module__headerWrapper_", "";
    ChannelHeaderInner in ChannelHeader, "div", "ChannelHeader.module__headerContainer_", "";
    Chat in ChannelGrid, "div", "", "channel.channel-chat-layout.container";
    /// The panel of the messages.
    Messages in Chat, "div", "ChannelChatLayout.module__messagesArea_", "";
    /// The panel of the message box.
    Composer in Chat, "div", "", "channel.channel-chat-layout.textarea-area";
    ComposerInput in Composer, "div", "", "channel.lexical-channel-textarea-content.textarea-outer";
    ComposerActions in Composer, "div", "", "channel.textarea.composer-action-stack";
    /// The panel of the member list.
    MemberList in ChannelGrid, "div", "MemberListContainer.module__memberListContainer_", "";
    MemberListScroll in MemberList, "div", "MemberListContainer.module__memberListScroller_", "";
    MemberListDivider in ChannelGrid, "div", "ChannelIndexPage.module__memberListDivider_", "";
    /// The panel of the search results.
    SearchPanel in ChannelGrid, "div", "ChannelIndexPage.module__searchPanel_", "";
    SearchResults in SearchPanel, "div", "ChannelSearchResults.module__container_", "";
    ChannelEmpty in ChannelGrid, "div", "ChannelIndexPage.module__emptyStateContent_", "";

    ThreadSplit in ChannelLayout, "div", "", "threads.thread-split-view.split";
    ThreadPanel in ThreadSplit, "div", "", "threads.thread-side-panel.panel";
    ThreadHeader in ThreadPanel, "div", "", "threads.thread-side-panel.panel-header.header";
    Forum in ChannelGrid, "div", "", "forum.forum-channel-view.view";
    ForumPosts in Forum, "div", "", "forum.forum-channel-view.scroller";

    Friends in DmLayout, "div", "DMFriendsView.module__container_",
        "channel.direct-message.dm-friends-view.container";
    FriendsColumn in Friends, "div", "DMFriendsView.module__mainColumn_", "";
    FriendsContent in FriendsColumn, "div", "DMFriendsView.module__content_", "";
    MembersPage in GuildMain, "div", "GuildMembersPage.module__pageContainer_", "";

    CallView in ChannelLayout, "div", "VoiceCallView.module__root_", "";
    CallBanner in ChannelLayout, "div", "DMChannelView.module__callBanner_", "";
    CompactCall in ChannelLayout, "div", "",
        "channel.channel-view.channel-compact-call-surface.compact-call-wrapper";

    ModalBackdrop in Body, "div", "Modal.module__modalBackdrop_", "";
    ModalSurface in Body, "div", "Modal.module__surface_", "";
    Modal in ModalSurface, "div", "Modal.module__root_", "";
    ContextMenu in Body, "div", "ContextMenu.module__contextMenu_", "ui.action-menu.context-menu.popup";
    Submenu in ContextMenu, "div", "ContextMenu.module__submenuPopover_",
        "ui.action-menu.context-menu.sub-menu.popup";
    GuildMenu in Body, "div", "", "guild.guild-header-popout.container";
    Inbox in Body, "div", "", "messaging.inbox-popout.container";
    Pins in Body, "div", "", "channel.channel-pins-popout.container";
    ThreadBrowser in Body, "div", "", "threads.thread-browser.container";
    SearchPopout in Body, "div", "", "channel.message-search-bar.message-search-bar.popout-container";
    ExpressionPicker in Body, "div", "", "expressions.expression-picker-popout.container";
    ExpressionContent in ExpressionPicker, "div", "", "expressions.expression-picker-popout.content";
    Tooltip in Body, "div", "Tooltip.module__tooltip_", "";
    Autocomplete in Composer, "div", "Autocomplete.module__container_", "";
    MessageActions in Messages, "div", "MessageActionBar.module__actionBar_", "";

    BlockquoteBar in Messages, "div", "Markup.module__blockquoteDivider_", "";
    Blockquote in Messages, "div", "Markup.module__blockquoteContainer_", "";
    AlertNote in Messages, "div", "Markup.module__alert_ Markup.module__alertNote_", "";
    AlertTip in Messages, "div", "Markup.module__alert_ Markup.module__alertTip_", "";
    AlertImportant in Messages, "div", "Markup.module__alert_ Markup.module__alertImportant_", "";
    AlertWarning in Messages, "div", "Markup.module__alert_ Markup.module__alertWarning_", "";
    AlertCaution in Messages, "div", "Markup.module__alert_ Markup.module__alertCaution_", "";

    ProfileCard in Body, "div", "ProfileCardLayout.module__profileCard_", "";
    ProfileCardAvatar in ProfileCard, "div", "ProfileCardBanner.module__avatarButton_", "";
    ProfileCardAvatarImage in ProfileCardAvatar, "div", "", "ui.status-aware-avatar.avatar", PRESENCE;
    ProfileCardInfo in ProfileCard, "div", "ProfileCardUserInfo.module__userInfoContainer_", "";
    ProfileCardPronouns in ProfileCardInfo, "div", "ProfileCardUserInfo.module__pronouns_", "";
    ProfileCardStatus in ProfileCard, "div", "UserProfilePopout.module__profileCustomStatus_", "";
    ProfileModal in ModalSurface, "div", "UserProfileModal.module__modalContainer_", "";
    ProfileModalAvatar in ProfileModal, "div", "UserProfileModal.module__avatarContainer_", "";
    ProfileModalAvatarImage in ProfileModalAvatar, "div", "", "ui.status-aware-avatar.avatar", PRESENCE;
    ProfileModalContent in ProfileModal, "div", "UserProfileModal.module__profileContentWrapper_", "";
    ProfileBio in ProfileModalContent, "div", "UserProfileShared.module__bioContainer_", "";
    /// Only bios have lists: messages leave their marks as written.
    List in ProfileBio, "ul", "", "";
    ListItem in List, "li", "", "";

    /// An avatar anywhere but on a profile.
    Avatar in App, "div", "BaseAvatar.module__container_", "ui.status-aware-avatar.avatar", PRESENCE;
    GuildItem in GuildRailContent, "div", "GuildsLayout.module__guildListItem_", "";
    FolderBackground in GuildRailContent, "div", "GuildFolderItem.module__expandedFolderBackground_", "";
    ChannelItem in ChannelList, "div", "ChannelItemSurface.module__channelItemSurface_", "",
        &[selected("ChannelItemSurface.module__channelItemSurfaceSelected_")];
    Nagbar in GuildsContent, "div", "GuildsLayout.module__nagbarStack_", "";
    /// The panel of what friends are playing.
    ActiveNow in Friends, "div", "ActiveNowSidebar.module__sidebar_", "";
    MentionedMessage in Messages, "div", "Message.module__messageMentioned_", "";
    Embed in Messages, "div", "EmbedCard.module__wrapper_ Embed.module__embedFull_", "";
    Attachment in Messages, "div", "AttachmentFile.module__attachmentContainer_", "";
    Reaction in Messages, "button", "MessageReactions.module__reactionButton_", "";
    /// The button of a forwarded message that goes to the original.
    ForwardSource in Messages, "button", "MessageAttachments.module__forwardedSourceButton_", "";
    MessagesFade in Messages, "div", "", "channel.messages.bottom-fade";
    JumpToPresent in Messages, "div", "", "channel.messages.jump-to-present-bar";
    TypingSlot in Composer, "div", "",
        "channel.lexical-channel-textarea-content.flx-channel-textarea-typing-slot";
    SlowmodeSlot in Composer, "div", "",
        "channel.lexical-channel-textarea-content.flx-channel-textarea-slowmode-slot";
    SearchMessage in SearchResults, "div", "ChannelSearchResults.module__messageItem_", "";
    ForumPost in ForumPosts, "div", "", "forum.forum-post-card.card.open";
    Toast in Body, "div", "Toast.module__toast_", "";
    SecondaryButton in App, "button", "Button.module__secondary_", "";
    Input in App, "input", "Input.module__input_", "";
    LiveBadge in App, "div", "LiveBadge.module__liveBadge_", "";
    SettingsSidebar in Modal, "div", "",
        "app.settings-modal-layout.settings-modal-desktop-sidebar.desktop-sidebar-inner";
    SettingsContent in Modal, "div", "",
        "app.settings-modal-layout.settings-modal-desktop-content-component.desktop-content";

    /// All that has no entry of its own, for rules that mean every element.
    Other in App, "div", "", "";
}

impl Part {
    #[must_use]
    pub const fn parent(self) -> Option<Self> {
        self.node().parent
    }

    /// Whether this part opens over other parts, whose content shows through it.
    #[must_use]
    pub const fn floats(self) -> bool {
        matches!(
            self,
            Self::Modal
                | Self::ContextMenu
                | Self::Submenu
                | Self::GuildMenu
                | Self::Inbox
                | Self::Pins
                | Self::ThreadBrowser
                | Self::SearchPopout
                | Self::ExpressionPicker
                | Self::Tooltip
                | Self::Autocomplete
                | Self::MessageActions
                | Self::ProfileCard
                | Self::ProfileModal
                | Self::JumpToPresent
                | Self::Toast
        )
    }

    /// The states this part has of its own, beyond the ones the pointer and the keyboard give.
    pub fn own_states(self) -> impl Iterator<Item = States> {
        self.node().marks.iter().map(|(state, _)| *state)
    }

    /// The path from the root to this part while it is in `states`.
    pub(super) fn path(self, states: States) -> Vec<Element> {
        let outside = states.outside();
        let mut path = vec![Element { part: self, states }];
        let mut above = self.parent();
        while let Some(part) = above {
            path.push(Element {
                part,
                states: outside,
            });
            above = part.parent();
        }
        path.reverse();
        path
    }
}

/// One element of the page: a part and the states it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Element {
    pub part: Part,
    pub states: States,
}

impl Element {
    pub(super) const fn tag(self) -> &'static str {
        self.part.node().tag
    }

    fn marks(self) -> impl Iterator<Item = Mark> {
        let marks = self.part.node().marks.iter();
        marks
            .filter(move |(state, _)| self.states.intersects(*state))
            .map(|(_, mark)| *mark)
    }

    pub(super) fn classes(self) -> impl Iterator<Item = &'static str> {
        let added = self.marks().filter_map(|mark| match mark {
            Mark::Class(class) => Some(class),
            Mark::Attribute(..) => None,
        });
        self.part
            .node()
            .classes
            .split_ascii_whitespace()
            .chain(added)
    }

    pub(super) fn attribute(self, name: &str) -> Option<Cow<'static, str>> {
        match name {
            "class" => {
                let classes: Vec<_> = self.classes().collect();
                (!classes.is_empty()).then(|| Cow::Owned(classes.join(" ")))
            }
            "data-flx" => {
                let flx = self.part.node().flx;
                (!flx.is_empty()).then_some(Cow::Borrowed(flx))
            }
            _ => self.marks().find_map(|mark| match mark {
                Mark::Attribute(marked, value) if marked == name => Some(Cow::Borrowed(value)),
                _ => None,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_hangs_from_the_root() {
        for &part in Part::ALL {
            assert_eq!(part.path(States::NONE)[0].part, Part::Html, "{part:?}");
        }
    }

    #[test]
    fn hovering_a_part_hovers_what_holds_it_and_selecting_does_not() {
        let path = Part::DmItem.path(States::HOVER.union(States::SELECTED));
        let (item, above) = path.split_last().unwrap();
        assert!(item.classes().any(|class| class.contains("Selected")));
        assert!(above.iter().all(|element| element.states == States::HOVER));
    }
}
