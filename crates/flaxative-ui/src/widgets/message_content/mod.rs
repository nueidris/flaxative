//! What a message row shows besides its author, time and text (Text chat spec §9.3), one
//! module per part, cloned from `fork:fluxer_app/src/features/channel/components/embeds/` and
//! the message components:
//!
//! - [`attachments`]: a message's files: the mosaic of pictures and videos, file cards,
//!   audio cards, spoilers, the ALT badge, the expired overlay and the hover toolbar.
//! - [`mosaic`]: the fixed grids of 2 to 10 pictures.
//! - [`file_card`]: a file that is not drawn inline, with its extension's icon.
//! - [`spoiler`]: the cover over a spoiler and when it shows.
//! - [`audio`]: the audio card, played through the store.
//! - [`sticker`]: stickers, 10 rem squares.
//! - [`embed`]: link previews and rich embeds: which show, the card, the suppress X.
//! - [`embed_media`]: an embed's image, GIF, GIFV, video poster or audio card.
//! - [`youtube`]: the YouTube poster with "Play video" and "Open in new tab".
//! - [`reply_preview`]: the line above a reply (`ReplyPreview.tsx`).
//! - [`forward`]: a forwarded message's snapshot (`MessageAttachments.tsx`,
//!   `ForwardedMessageContent`).
//! - [`poll`]: a poll and the card of its result (`Poll.tsx`, `PollResultMessage.tsx`).
//! - [`system`]: system messages: joins, pins, group DM changes, calls, threads
//!   (`SystemMessage.tsx` and the components of `MessageComponentUtils.tsx`).
//! - [`reactions`]: the reactions row under the content (`MessageReactions.tsx`).
//! - [`invite`]: the invite cards under a message (`InviteEmbed.tsx`, Daily use 34a).
//!
//! In a message they come in the original's order: the text, the poll, attachments, embeds,
//! stickers, then the reactions.
//!
//! Pictures are view data and load through [`Images`](crate::images::Images) like avatars;
//! everything else the user does here is an [`attachments::Message`] or an
//! [`embed::Message`] the message view turns into a `UserAction`.

pub mod attachments;
pub mod audio;
pub mod embed;
pub mod embed_media;
pub mod file_card;
pub mod forward;
pub mod invite;
pub mod mosaic;
pub mod poll;
pub mod reactions;
pub mod reply_preview;
pub mod spoiler;
pub mod sticker;
pub mod system;
pub mod text_preview;
pub mod voice_message;
pub mod youtube;

/// What a channel lets its viewers do with media (spec §18.2.2,
/// `fork:fluxer_app/src/features/channel/utils/MediaDownloadPolicy.ts`): with `downloads`
/// off (a media channel with `HIDE_MEDIA_DOWNLOAD_OPTIONS`) the Download, Open in browser and
/// Copy buttons of attachments and of the lightbox are not drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaPolicy {
    pub downloads: bool,
}

impl Default for MediaPolicy {
    fn default() -> Self {
        Self { downloads: true }
    }
}
