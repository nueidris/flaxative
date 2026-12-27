//! The plus menu (`textarea/TextareaPlusMenu.tsx`): "Upload file", "Upload your message as a
//! file" (with text in the composer), "Send voice message" (voice messages spec §5.3), "Create
//! poll" (where the user may post one) and the "Customize" submenu that shows or hides the
//! input buttons. It opens above the plus button; two presses of the button within
//! [`DOUBLE_PRESS`] open the file dialog instead (`LexicalChannelTextareaContent.tsx`). "Create
//! thread" and "Send gift" are not offered on this menu.

use std::time::Duration;

use flaxative_core::chat::ChatSettings;
use flaxative_core::chat::polls::PollBlock;
use iced::{Point, Rectangle};

use super::buttons::InputButton;
use crate::widgets::context_menu::{self, ITEM_HEIGHT, Item, Menu};

/// Two presses of the plus button within this open the file dialog.
pub const DOUBLE_PRESS: Duration = Duration::from_millis(500);
/// Between the button and the menu.
const OFFSET: f32 = 8.0;
/// `.contextMenu`'s padding and border around the rows.
const CARD_CHROME: f32 = 2.0 * 6.0 + 2.0 * 1.0;
/// The submenu that toggles the input buttons.
const CUSTOMIZE: &str = "Customize";

/// A row of the plus menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlusItem {
    /// "Upload file": the file dialog.
    UploadFile,
    /// "Upload your message as a file": the draft becomes `message.txt`.
    UploadAsFile,
    /// "Send voice message": the voice message modal (voice messages spec §5.3).
    SendVoiceMessage,
    /// "Create poll": the form of `modals::poll_create`.
    CreatePoll,
}

impl PlusItem {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::UploadFile => "Upload file",
            Self::UploadAsFile => "Upload your message as a file",
            Self::SendVoiceMessage => "Send voice message",
            Self::CreatePoll => "Create poll",
        }
    }
}

/// "You can't upload files in this channel." (`TextareaPlusMenu.tsx:158`).
pub const CANNOT_UPLOAD: &str = "You can't upload files in this channel.";
/// The voice message keybind, as the menu shows it (`TextareaPlusMenu.tsx:161`).
pub const VOICE_KEYBIND: &str = "Ctrl+Alt+V";

/// The rows above "Customize": "Upload file" when the user may attach files and send, the
/// message-as-file row when there is text too; "Send voice message" after them except in a
/// draft (a forum's new post), disabled without both permissions.
#[must_use]
pub fn items(can_send: bool, can_attach: bool, has_text: bool, draft: bool) -> Vec<PlusItem> {
    let mut items = Vec::new();
    if can_send && can_attach {
        items.push(PlusItem::UploadFile);
        if has_text {
            items.push(PlusItem::UploadAsFile);
        }
    }
    if !draft {
        items.push(PlusItem::SendVoiceMessage);
    }
    items
}

/// Whether "Create poll" is under them, given what [blocks](flaxative_core::chat::poll_block) a
/// poll: not without "Send polls" (`LexicalChannelTextareaContent.tsx:448`). A user who cannot
/// send at all sees it [disabled]; slowmode is the form's to wait for.
#[must_use]
pub fn offers_poll(block: Option<PollBlock>, can_send: bool) -> bool {
    match block {
        Some(PollBlock::Channel) => false,
        Some(PollBlock::Permission) => !can_send,
        Some(PollBlock::Slowmode) | None => true,
    }
}

/// The hint under a row: why it is disabled (`super::CANNOT_SEND`, [`CANNOT_UPLOAD`]), or else
/// the keybind of "Send voice message".
#[must_use]
pub fn hint(item: PlusItem, can_send: bool, can_attach: bool) -> Option<&'static str> {
    match item {
        PlusItem::SendVoiceMessage | PlusItem::CreatePoll if !can_send => Some(super::CANNOT_SEND),
        PlusItem::SendVoiceMessage if !can_attach => Some(CANNOT_UPLOAD),
        PlusItem::SendVoiceMessage => Some(VOICE_KEYBIND),
        PlusItem::UploadFile | PlusItem::UploadAsFile | PlusItem::CreatePoll => None,
    }
}

/// Whether a row is drawn disabled (`!canSendMessages || !canAttachFiles` for the voice row,
/// `!canSendMessages` for the poll's).
#[must_use]
pub fn disabled(item: PlusItem, can_send: bool, can_attach: bool) -> bool {
    match item {
        PlusItem::SendVoiceMessage => !(can_send && can_attach),
        PlusItem::CreatePoll => !can_send,
        PlusItem::UploadFile | PlusItem::UploadAsFile => false,
    }
}

/// What the menu tells the composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuMessage {
    Item(PlusItem),
    /// A switch of the "Customize" submenu.
    Toggle(InputButton),
    /// Open (`true`) or close the "Customize" submenu.
    Customize(bool),
    Close,
}

/// The menu for the plus button at `anchor` (window coordinates).
pub fn menu<'a, Message: Clone + 'a>(
    rows: &[PlusItem],
    (can_send, can_attach): (bool, bool),
    settings: &ChatSettings,
    anchor: Rectangle,
    customize_open: bool,
    on: impl Fn(MenuMessage) -> Message + Clone + 'a,
) -> Menu<'a, Message> {
    let mut items: Vec<Item<'a, Message>> = rows
        .iter()
        .map(|item| Item::Action {
            label: item.label().to_owned(),
            on_press: on(MenuMessage::Item(*item)),
            danger: false,
            hint: hint(*item, can_send, can_attach).map(str::to_owned),
            disabled: disabled(*item, can_send, can_attach),
            icon: None,
        })
        .collect();
    let customize = items.len();
    items.push(Item::Submenu {
        label: CUSTOMIZE.to_owned(),
        on_press: None,
        items: InputButton::ALL
            .into_iter()
            .map(|button| Item::Toggle {
                label: button.customize_label().to_owned(),
                checked: button.shown(settings),
                on_toggle: on(MenuMessage::Toggle(button)),
            })
            .collect(),
    });
    let height = ITEM_HEIGHT * items.len() as f32 + CARD_CHROME;
    let on_submenu = on.clone();
    Menu {
        items,
        anchor: Point::new(anchor.x, (anchor.y - OFFSET - height).max(0.0)),
        open_submenu: customize_open.then_some(customize),
        on_submenu: Box::new(move |open| on_submenu(MenuMessage::Customize(open.is_some()))),
        on_close: on(MenuMessage::Close),
    }
}

/// `base` with the menu open over it.
pub fn view<'a, Message: Clone + 'a>(
    base: impl Into<crate::Element<'a, Message>>,
    menu: Menu<'a, Message>,
) -> crate::Element<'a, Message> {
    context_menu::view(base, menu)
}
