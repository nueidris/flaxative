//! Advanced → Chat: the chat settings the original lists only in its Advanced tab
//! (`fork:fluxer_app/src/features/user/components/modals/tabs/advanced_settings_tab/
//! AdvancedChatControls.tsx`; labels and descriptions from
//! `settings_utils/search_index/ChatSettingsIndex.ts`, in its order; Text chat spec §3.8),
//! each a row with its label and description on the left and its control on the right. Four
//! rows are a "Configure" button that opens a dialog of switches ([`group_over`]):
//! "Media buttons", "Message action bar", "Expression autocomplete" and "Message input
//! buttons".
//!
//! Two switches ask first, as the original's do ([`Confirm`], drawn by [`confirm_over`]):
//! "Trust all external links" (`TrustAllExternalLinksControl`,
//! `chat_settings_tab/ChatSettingsTabLinksTab.tsx:33-95`), the account's synced trusted
//! domains holding `*` (Daily use 22c, 37c; #417), and "Hide muted channels by default"
//! (`HideMutedChannelsByDefaultControl`, `AdvancedChatControls.tsx:645-722`), the account's
//! synced `default_hide_muted_channels`, whose dialog asks whether every community follows or
//! only new ones ([`UserAction::SetDefaultHideMutedChannels`]).
//!
//! Not here yet: "Search engines", "Translators" and "Reverse image search" (the parity long
//! tail, spec §17 Q5).

use std::fmt;

use flaxative_core::App;
use flaxative_core::UserAction;
use flaxative_core::chat::links::trusts_all_links;
use flaxative_core::chat::settings::{ChatSettingChange, ChatSettings, display};
use flaxative_core::theme_css::Part;
use iced::widget::text::LineHeight;
use iced::widget::{
    Column, button, column, container, mouse_area, opaque, row, space, stack, svg, text, toggler,
};
use iced::{Border, Center, Fill, Padding, Pixels};

use super::voice_video::control_row;
use super::{BODY_LINE_HEIGHT, BODY_SIZE, section};
use crate::Element;
use crate::screens::main::message_actions::confirm::{
    self as confirm_modal, backdrop_over, card_style,
};
use crate::screens::main::screenshare::picker::on_escape;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::theme::{DARK, Theme, palette};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::modal;

/// The section's heading (the Advanced tab's chat category, `MESSAGES_AND_MEDIA_DESCRIPTOR`).
pub const TITLE: &str = "Chat";
/// `CONFIGURE_DESCRIPTOR`.
pub const CONFIGURE: &str = "Configure";

/// `.root.medium { width: 37.5rem }`.
const DIALOG_WIDTH: f32 = 600.0;
const DIALOG_TITLE_SIZE: f32 = 18.0;
const CLOSE_BUTTON: f32 = 32.0;
const CLOSE_GLYPH: f32 = 20.0;

/// A row's switch dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    MediaButtons,
    MessageActionBar,
    ExpressionAutocomplete,
    InputButtons,
}

impl Group {
    /// The row's label, also the dialog's title.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::MediaButtons => "Media buttons",
            Self::MessageActionBar => "Message action bar",
            Self::ExpressionAutocomplete => "Expression autocomplete",
            Self::InputButtons => "Message input buttons",
        }
    }

    /// The row's description.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::MediaButtons => {
                "Customize which buttons and indicators appear on media attachments and embeds"
            }
            Self::MessageActionBar => {
                "Customize the action bar that appears when hovering over messages"
            }
            Self::ExpressionAutocomplete => {
                "Pick what appears when you type a colon in the message input"
            }
            Self::InputButtons => "Pick which buttons show in the message input",
        }
    }
}

/// A switch that asks first, with the value it was turned to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Confirm {
    /// "Trust all external links" turned on ("Trust all external links?") or off ("Stop
    /// trusting all links?"); `ChatSettingsTabLinksTab.tsx:37-79`.
    TrustAllLinks(bool),
    /// "Hide muted channels by default" turned on ("Hide muted channels by default?") or off
    /// ("Stop hiding muted channels by default?"); `AdvancedChatControls.tsx:647-712`.
    HideMutedChannelsByDefault(bool),
}

/// What a [`Confirm`]'s dialog shows (`ConfirmModal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfirmModel {
    pub title: &'static str,
    pub body: &'static str,
    /// The primary button.
    pub primary: &'static str,
    /// The primary button is red (`primaryVariant="danger"`).
    pub danger: bool,
    /// The secondary button: "Cancel", or the second answer.
    pub secondary: &'static str,
}

/// A button of a [`Confirm`]'s dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Choice {
    /// `onPrimary`.
    Primary,
    /// `onSecondary`, or Cancel when the dialog has no second answer.
    Secondary,
}

impl Confirm {
    /// The dialog a change of a row switch asks first, if it asks.
    #[must_use]
    pub const fn of(change: &ChatSettingChange) -> Option<Self> {
        match change {
            ChatSettingChange::TrustAllLinks(on) => Some(Self::TrustAllLinks(*on)),
            ChatSettingChange::HideMutedChannelsByDefault(hide) => {
                Some(Self::HideMutedChannelsByDefault(*hide))
            }
            _ => None,
        }
    }

    /// The dialog's strings (the original's English source).
    #[must_use]
    pub const fn model(self) -> ConfirmModel {
        match self {
            Self::TrustAllLinks(true) => ConfirmModel {
                title: "Trust all external links?",
                body: "This will trust all external links and skip the warning for every \
                       domain. Your existing trusted domains will be replaced. This is less \
                       secure.",
                primary: "Trust all",
                danger: true,
                secondary: confirm_modal::CANCEL,
            },
            Self::TrustAllLinks(false) => ConfirmModel {
                title: "Stop trusting all links?",
                body: "External link warnings will be shown again. You will need to add \
                       trusted domains individually.",
                primary: "Disable trust all",
                danger: false,
                secondary: confirm_modal::CANCEL,
            },
            Self::HideMutedChannelsByDefault(true) => ConfirmModel {
                title: "Hide muted channels by default?",
                body: "New communities you join will automatically have muted channels \
                       hidden. Would you also like to apply this setting to all your existing \
                       communities?",
                primary: "Apply to all communities",
                danger: false,
                secondary: NEW_COMMUNITIES_ONLY,
            },
            Self::HideMutedChannelsByDefault(false) => ConfirmModel {
                title: "Stop hiding muted channels by default?",
                body: "New communities you join will no longer have muted channels hidden \
                       automatically. Would you also like to show muted channels in all your \
                       existing communities?",
                primary: "Show in all communities",
                danger: false,
                secondary: NEW_COMMUNITIES_ONLY,
            },
        }
    }

    /// The store's action for `choice`; none for Cancel.
    #[must_use]
    pub const fn answer(self, choice: Choice) -> Option<UserAction> {
        match (self, choice) {
            (Self::TrustAllLinks(on), Choice::Primary) => Some(UserAction::SetChatSetting(
                ChatSettingChange::TrustAllLinks(on),
            )),
            (Self::TrustAllLinks(_), Choice::Secondary) => None,
            (Self::HideMutedChannelsByDefault(hide), choice) => {
                Some(UserAction::SetDefaultHideMutedChannels {
                    hide,
                    apply_to_all: matches!(choice, Choice::Primary),
                })
            }
        }
    }
}

/// `NEW_COMMUNITIES_ONLY_DESCRIPTOR`.
pub const NEW_COMMUNITIES_ONLY: &str = "New communities only";

/// What the user did in the section or a dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A switch, of a row or of a dialog.
    Set(ChatSettingChange),
    /// "Configure" of a row.
    Open(Group),
    /// The dialog's close button, or a click beside it.
    Close,
    /// A row switch that asks first was turned: its dialog opens.
    Ask(Confirm),
    /// A button of a [`Confirm`]'s dialog; the dialog closes.
    Answer(Confirm, Choice),
    /// Escape, or a click beside a [`Confirm`]'s dialog: it closes and nothing changes.
    Dismiss,
    /// A switch of the Advanced rows (Settings plan Task 20).
    Setting(SettingRow, bool),
}

/// A row of the Advanced rows (Settings spec §12) in this section: a setting of the user
/// settings rather than of the chat settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingRow {
    /// "Send file messages in order": the synced `sequential_file_send`.
    SequentialFileSend,
    /// "Hide messages from blocked users": `[chat] hide_blocked_messages`, this machine's.
    HideBlockedMessages,
}

impl SettingRow {
    /// `SEQUENTIAL_FILE_SEND_DESCRIPTOR` (`UserMessageDescriptors.ts:392-393`),
    /// `HIDE_MESSAGES_FROM_BLOCKED_USERS_DESCRIPTOR` (`AdvancedSettingsIndex.ts:61-64`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::SequentialFileSend => "Send file messages in order",
            Self::HideBlockedMessages => "Hide messages from blocked users",
        }
    }

    /// `ENSURES_FILES_ARE_SENT_IN_THE_ORDER_THEY_WERE_ADDED_DESCRIPTOR`
    /// (`ChatSettingsIndex.ts:156-157`), `MESSAGES_FROM_BLOCKED_USERS_DONT_SHOW_DESCRIPTOR`
    /// (`AdvancedSettingsIndex.ts:73-74`).
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::SequentialFileSend => "Ensures file messages appear in the order you sent them",
            Self::HideBlockedMessages => {
                "Messages from people you've blocked don't show up in channels at all"
            }
        }
    }

    /// The store's action for turning it to `on`.
    #[must_use]
    pub fn action(self, on: bool) -> UserAction {
        use flaxative_core::settings::{LocalChange, PrefsChange, SettingsAction};
        UserAction::Settings(match self {
            Self::SequentialFileSend => {
                SettingsAction::WritePrefs(vec![PrefsChange::SequentialFileSend(on)])
            }
            Self::HideBlockedMessages => {
                SettingsAction::Local(LocalChange::HideBlockedMessages(on))
            }
        })
    }
}

/// A switch: its label, its state, whether it can be used, and the change it makes.
#[derive(Clone, Copy)]
pub struct Switch {
    pub label: &'static str,
    pub value: bool,
    /// Greyed out (`disabled`): what it depends on is off.
    pub disabled: bool,
    pub change: fn(bool) -> ChatSettingChange,
}

impl Switch {
    fn new(label: &'static str, value: bool, change: fn(bool) -> ChatSettingChange) -> Self {
        Self {
            label,
            value,
            disabled: false,
            change,
        }
    }
}

impl fmt::Debug for Switch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Switch")
            .field("label", &self.label)
            .field("value", &self.value)
            .field("disabled", &self.disabled)
            .finish_non_exhaustive()
    }
}

/// Two switches are the same when they read the same; the change is what the label says.
impl PartialEq for Switch {
    fn eq(&self, other: &Self) -> bool {
        self.label == other.label && self.value == other.value && self.disabled == other.disabled
    }
}

impl Eq for Switch {}

/// One row of the section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// A switch on the right.
    Switch {
        switch: Switch,
        description: &'static str,
    },
    /// "Configure" on the right, opening the group's dialog.
    Configure(Group),
    /// A switch of the Advanced rows (Settings plan Task 20).
    Setting { row: SettingRow, value: bool },
}

/// What the section shows: its rows, and the switches of every dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdvancedChatModel {
    pub rows: Vec<Row>,
    pub media_buttons: Vec<Switch>,
    pub message_action_bar: Vec<Switch>,
    pub expression_autocomplete: Vec<Switch>,
    pub input_buttons: Vec<Switch>,
}

impl AdvancedChatModel {
    /// The switches of `group`'s dialog.
    #[must_use]
    pub fn group(&self, group: Group) -> &[Switch] {
        match group {
            Group::MediaButtons => &self.media_buttons,
            Group::MessageActionBar => &self.message_action_bar,
            Group::ExpressionAutocomplete => &self.expression_autocomplete,
            Group::InputButtons => &self.input_buttons,
        }
    }
}

/// The section as the store's chat settings have it.
#[must_use]
pub fn model(app: &App) -> AdvancedChatModel {
    let settings: &ChatSettings = &app.chat.settings;
    let me = app.session.user().map(|me| me.id);
    let switch = |label, value, description, change| Row::Switch {
        switch: Switch::new(label, value, change),
        description,
    };
    let rows = vec![
        switch(
            "Automatically send GIFs when selected",
            settings.auto_send_gifs,
            "Automatically send GIFs from the picker without confirmation",
            ChatSettingChange::AutoSendGifs,
        ),
        switch(
            "Save GIF favorites as saved media",
            settings.save_gif_favorites_as_saved_media,
            "Choose how starred GIF favorites are stored",
            ChatSettingChange::SaveGifFavoritesAsSavedMedia,
        ),
        Row::Configure(Group::MediaButtons),
        switch(
            "Upload attachments before sending",
            settings.uploads_before_sending(me),
            "Start uploading attachments as soon as they are added to the message input",
            ChatSettingChange::UploadAttachmentsBeforeSending,
        ),
        switch(
            "Strip tracking parameters from URLs",
            display(app).sanitize_urls,
            "Automatically remove tracking parameters from URLs in messages you send",
            ChatSettingChange::SanitizeUrls,
        ),
        switch(
            "Trust all external links",
            trusts_all_links(app),
            "Skip the external link warning for all domains",
            ChatSettingChange::TrustAllLinks,
        ),
        Row::Configure(Group::MessageActionBar),
        Row::Configure(Group::ExpressionAutocomplete),
        Row::Configure(Group::InputButtons),
        switch(
            "Turn text smileys into emoji",
            settings.convert_emoticons,
            "Swap common text faces such as :) and <3 for emoji when sending messages",
            ChatSettingChange::ConvertEmoticons,
        ),
        switch(
            "Keep attachments when clearing an edit",
            settings.keep_attachments_on_empty_edit,
            "When this is off, clearing the text of a message with attachments asks you to \
             delete the message",
            ChatSettingChange::KeepAttachmentsOnEmptyEdit,
        ),
        switch(
            "Scroll to bottom when sending a message",
            settings.scroll_to_bottom_on_send,
            "Choose how chat moves after you send a message",
            ChatSettingChange::ScrollToBottomOnSend,
        ),
        switch(
            "Skip \"Mark all as read\" confirmation",
            settings.skip_mark_all_read_confirmation,
            "Mark all unread inbox channels as read immediately, without asking to confirm",
            ChatSettingChange::SkipMarkAllReadConfirmation,
        ),
        switch(
            "Double-click a message to edit or reply",
            settings.message_double_click_actions,
            "Double-click your own message to edit it, or someone else's message to reply to it",
            ChatSettingChange::MessageDoubleClickActions,
        ),
        switch(
            "Hide muted channels by default",
            display(app).default_hide_muted_channels,
            "Hide channels you've muted from community sidebars",
            ChatSettingChange::HideMutedChannelsByDefault,
        ),
        // The Advanced rows (Settings plan Task 20), in the original's order: the chat
        // index's last entry, then the Advanced index's.
        Row::Setting {
            row: SettingRow::SequentialFileSend,
            value: flaxative_core::selectors::settings_pages::accessibility(app)
                .sequential_file_send,
        },
        Row::Setting {
            row: SettingRow::HideBlockedMessages,
            value: app
                .machine
                .settings
                .as_ref()
                .is_some_and(|settings| settings.chat_local.hide_blocked_messages),
        },
    ];
    let bar = settings.show_message_action_bar;
    let only_more = settings.show_message_action_bar_only_more;
    let message_action_bar = vec![
        Switch::new(
            "Show message action bar",
            bar,
            ChatSettingChange::ShowMessageActionBar,
        ),
        Switch {
            disabled: !bar,
            ..Switch::new(
                "Show only the more button",
                only_more,
                ChatSettingChange::ShowMessageActionBarOnlyMore,
            )
        },
        Switch {
            disabled: !bar || only_more,
            ..Switch::new(
                "Show quick reactions",
                settings.show_message_action_bar_quick_reactions,
                ChatSettingChange::ShowMessageActionBarQuickReactions,
            )
        },
        Switch {
            disabled: !bar || only_more,
            ..Switch::new(
                "Enable Shift to expand",
                settings.show_message_action_bar_shift_expand,
                ChatSettingChange::ShowMessageActionBarShiftExpand,
            )
        },
    ];
    let media_buttons = vec![
        Switch::new(
            "Show GIF indicator",
            settings.show_gif_indicator,
            ChatSettingChange::ShowGifIndicator,
        ),
        Switch::new(
            "Show attachment expiration indicator",
            settings.show_attachment_expiry_indicator,
            ChatSettingChange::ShowAttachmentExpiryIndicator,
        ),
        Switch::new(
            "Show delete button",
            settings.show_media_delete_button,
            ChatSettingChange::ShowMediaDeleteButton,
        ),
        Switch::new(
            "Show download button",
            settings.show_media_download_button,
            ChatSettingChange::ShowMediaDownloadButton,
        ),
        Switch::new(
            "Show favorite button",
            settings.show_media_favorite_button,
            ChatSettingChange::ShowMediaFavoriteButton,
        ),
        Switch::new(
            "Show suppress embeds button",
            settings.show_suppress_embeds_button,
            ChatSettingChange::ShowSuppressEmbedsButton,
        ),
    ];
    let expression_autocomplete = vec![
        Switch::new(
            "Show default emojis in expression autocomplete",
            settings.autocomplete_default_emojis,
            ChatSettingChange::AutocompleteDefaultEmojis,
        ),
        Switch::new(
            "Show custom emojis in expression autocomplete",
            settings.autocomplete_custom_emojis,
            ChatSettingChange::AutocompleteCustomEmojis,
        ),
        Switch::new(
            "Show stickers in expression autocomplete",
            settings.autocomplete_stickers,
            ChatSettingChange::AutocompleteStickers,
        ),
        Switch::new(
            "Show saved media in expression autocomplete",
            settings.autocomplete_memes,
            ChatSettingChange::AutocompleteMemes,
        ),
    ];
    let input_buttons = vec![
        Switch::new(
            "Show GIFs button",
            settings.show_gif_button,
            ChatSettingChange::ShowGifButton,
        ),
        Switch::new(
            "Show media button",
            settings.show_memes_button,
            ChatSettingChange::ShowMemesButton,
        ),
        Switch::new(
            "Show stickers button",
            settings.show_stickers_button,
            ChatSettingChange::ShowStickersButton,
        ),
        Switch::new(
            "Show emoji button",
            settings.show_emoji_button,
            ChatSettingChange::ShowEmojiButton,
        ),
        Switch::new(
            "Show send button",
            settings.show_send_button,
            ChatSettingChange::ShowSendButton,
        ),
    ];
    AdvancedChatModel {
        rows,
        media_buttons,
        message_action_bar,
        expression_autocomplete,
        input_buttons,
    }
}

/// The store's action for `message`; none for opening and closing a dialog (the screen's
/// [`State`](super::State)), and none for a switch that asks first until it is answered.
#[must_use]
pub fn update(message: Message) -> Option<UserAction> {
    match message {
        Message::Set(change) => Some(UserAction::SetChatSetting(change)),
        Message::Answer(confirm, choice) => confirm.answer(choice),
        Message::Setting(row, on) => Some(row.action(on)),
        Message::Open(_) | Message::Close | Message::Ask(_) | Message::Dismiss => None,
    }
}

/// What turning `switch` to `value` sends: its change, or the dialog that asks first.
#[must_use]
pub fn toggled(switch: &Switch, value: bool) -> Message {
    let change = (switch.change)(value);
    Confirm::of(&change).map_or(Message::Set(change), Message::Ask)
}

/// A row's switch (`<Switch compact>`), inert when `disabled`.
pub(crate) fn compact_switch<'a, M: 'a>(
    value: bool,
    disabled: bool,
    on_toggle: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
    let toggler = toggler(value).size(20);
    if disabled {
        toggler.into()
    } else {
        toggler.on_toggle(on_toggle).into()
    }
}

/// A switch, greyed out and inert when disabled.
fn toggle<'a>(switch: &Switch) -> Element<'a, Message> {
    let toggler = toggler(switch.value).size(20);
    if switch.disabled {
        toggler.into()
    } else {
        let switch = *switch;
        toggler
            .on_toggle(move |value| toggled(&switch, value))
            .into()
    }
}

/// Draws the section.
pub fn view<'a>(model: &AdvancedChatModel) -> Element<'a, Message> {
    let mut content = Column::new().spacing(DARK.spacing.s4);
    for item in &model.rows {
        let row = match item {
            Row::Switch {
                switch,
                description,
            } => control_row(switch.label, Some(description), toggle(switch)),
            Row::Configure(group) => {
                control_row(group.label(), Some(group.description()), configure(*group))
            }
            Row::Setting { row, value } => {
                let row = *row;
                control_row(
                    row.label(),
                    Some(row.description()),
                    compact_switch(*value, false, move |on| Message::Setting(row, on)),
                )
            }
        };
        content = content.push(row);
    }
    section(TITLE, None, Some(content.into()))
}

/// "Configure", with its gear (`<Button variant="secondary" compact leftIcon={<GearIcon/>}>`).
fn configure<'a>(group: Group) -> Element<'a, Message> {
    button(
        row![
            svg(icons::svg(IconName::Gear))
                .width(14.0)
                .height(14.0)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().button_secondary_text),
                }),
            text(CONFIGURE).size(BODY_SIZE),
        ]
        .spacing(6.0)
        .align_y(Center),
    )
    .on_press(Message::Open(group))
    .style(palette::button::secondary)
    .into()
}

/// A `SwitchGroupItem` of a dialog: the label, the switch at the end; dimmed when disabled.
fn group_switch<'a>(switch: &Switch) -> Element<'a, Message> {
    let disabled = switch.disabled;
    row![
        text(switch.label)
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .width(Fill)
            .style(move |theme: &Theme| text::Style {
                color: disabled.then_some(theme.colors().text_tertiary),
            }),
        toggle(switch),
    ]
    .spacing(DARK.spacing.s3)
    .align_y(Center)
    .into()
}

/// `screen` with `group`'s dialog over it, in the middle, on a dimmed backdrop that closes it
/// when clicked (`SwitchGroupSettingsModal`, `Modal.Root size="medium"`).
pub fn group_over<'a>(
    screen: Element<'a, super::Message>,
    model: &AdvancedChatModel,
    group: Group,
) -> Element<'a, super::Message> {
    let close = super::Message::AdvancedChat(Message::Close);
    let backdrop = container(space()).width(Fill).height(Fill);
    let backdrop = mouse_area(backdrop.style(modal::backdrop_style)).on_press(close);
    let dialog = opaque(dialog(model, group).map(super::Message::AdvancedChat));
    stack![screen, backdrop, container(dialog).center(Fill)].into()
}

/// The dialog: the group's title and the close button, then its switch group.
fn dialog<'a>(model: &AdvancedChatModel, group: Group) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let close = button(
        container(
            svg(icons::svg(IconName::X))
                .width(CLOSE_GLYPH)
                .height(CLOSE_GLYPH)
                .style(palette::svg::icon),
        )
        .center(Fill),
    )
    .width(CLOSE_BUTTON)
    .height(CLOSE_BUTTON)
    .padding(0)
    .on_press(Message::Close)
    .style(palette::button::ghost);
    let header = row![
        text(group.label())
            .size(DIALOG_TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .width(Fill),
        close,
    ]
    .align_y(Center);
    let switches = super::chat::switch_group(
        model
            .group(group)
            .iter()
            .map(group_switch)
            .collect::<Vec<_>>(),
    );
    container(
        column![
            container(header).padding(Padding {
                top: spacing.s4,
                bottom: spacing.s2,
                left: spacing.s4,
                right: spacing.s3,
            }),
            container(switches).padding(Padding {
                top: spacing.s2,
                bottom: spacing.s4,
                left: spacing.s4,
                right: spacing.s4,
            }),
        ]
        .width(Fill),
    )
    .width(DIALOG_WIDTH)
    .style(surface(Part::Modal, |theme: &Theme| container::Style {
        border: Border {
            color: theme.colors().background_header_secondary,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..palette::container::secondary(theme)
    }))
    .on_glass(Part::Modal, modal::RADIUS)
}

/// `screen` with `confirm`'s dialog over it (`ConfirmModal`, `Modal.Root size="small"`): the
/// title, the question, then the secondary and the primary buttons. Escape and a click on the
/// backdrop close it ([`Message::Dismiss`]).
pub fn confirm_over<'a>(
    screen: Element<'a, super::Message>,
    confirm: Confirm,
) -> Element<'a, super::Message> {
    let dismiss = super::Message::AdvancedChat(Message::Dismiss);
    let card = confirm_card(confirm).map(super::Message::AdvancedChat);
    stack![
        screen,
        on_escape(backdrop_over(card, dismiss.clone()), Some(dismiss)),
    ]
    .into()
}

/// `.layout { padding: 1rem }`, `.content { padding: 0 1rem 1rem }`, `.footer { gap: 0.5rem }`
/// (`Modal.module.css`), as the message actions' confirm.
const CONFIRM_PADDING: f32 = 16.0;
const CONFIRM_FOOTER_GAP: f32 = 8.0;
/// `.description { font-size: 0.875rem; line-height: 1.4 }`.
const CONFIRM_BODY_SIZE: f32 = 14.0;

/// The dialog's card.
fn confirm_card<'a>(confirm: Confirm) -> Element<'a, Message> {
    use crate::widgets::button as buttons;

    let model = confirm.model();
    let primary = if model.danger {
        buttons::secondary(model.primary).style(palette::button::danger)
    } else {
        buttons::primary(model.primary)
    };
    let footer = row![
        space().width(Fill),
        buttons::secondary(model.secondary).on_press(Message::Answer(confirm, Choice::Secondary)),
        primary.on_press(Message::Answer(confirm, Choice::Primary)),
    ]
    .spacing(CONFIRM_FOOTER_GAP);
    container(column![
        container(confirm_modal::title(model.title)).padding(CONFIRM_PADDING),
        container(
            text(model.body)
                .size(CONFIRM_BODY_SIZE)
                .line_height(LineHeight::Relative(1.4))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        )
        .padding(Padding {
            top: 0.0,
            right: CONFIRM_PADDING,
            bottom: CONFIRM_PADDING,
            left: CONFIRM_PADDING,
        }),
        container(footer).padding(CONFIRM_PADDING),
    ])
    .width(confirm_modal::WIDTH)
    .style(card_style)
    .on_glass(Part::Modal, modal::RADIUS)
}
