//! Actions on one attachment or embed of a message (Daily use 22a, #376; spec §3.9): the
//! media viewer's toolbar and the hover bar of an attachment.
//!
//! - "Delete attachment" (`useDeleteAttachment.tsx`): the author only
//!   ([`can_delete_attachment`]); asks first with [`Confirm::DeleteAttachment`] unless
//!   `confirmed` (Shift skips it), then `DELETE /channels/{c}/messages/{m}/attachments/{a}`
//!   ([`ApiRequest::DeleteAttachment`]). [`confirm_text`] and [`confirm_accept`] give the
//!   dialog's strings and its accepting action.
//! - Saved media (`useMediaFavorite.tsx:88-128`): an item whose content hash is among the
//!   saved media ([`is_favorited`]) is removed (`DELETE /users/@me/memes/{id}`, "Removed from
//!   saved media"); any other opens the "Add to saved media" modal ([`saved_media_draft`]),
//!   whose Save sends `POST /channels/{c}/messages/{m}/memes {attachment_id | embed_index,
//!   name, alt_text?, tags?}` ("Added to saved media").
//! - "Copy media to clipboard" (`MediaMenuData.tsx:415-505`): an image is fetched from the
//!   proxy as PNG, else the proxy, else the original
//!   ([`ClipboardWrite::Image`] with its [`MediaRef::fallbacks`]); a video or audio item
//!   copies its URL ("URL copied to clipboard", the original without Electron's file
//!   clipboard), another file its link ("Link copied to clipboard").
//! - "Forward media" (`MediaViewerModal.tsx:462-493`): the message's forward with
//!   `attachment_ids: [id]` or `embed_indices: [i]`, the comment following as its own
//!   message.
//!
//! - "Download" (#1211): the save dialog ([`FileDialog::SaveAttachment`]); the runtime
//!   answers with [`CoreEvent::MediaSave`], whose toast names the file ([`saved_toast`]).
//!
//! The toasts are [`AttachmentActions::toast`], counted by [`AttachmentActions::toasts`]: the
//! screen puts up the toast each time the count grows. The image copy's own toasts
//! ([`COPYING_IMAGE`], [`IMAGE_COPIED`]) are not sent yet: the runtime does not report a
//! copy's end.

use std::collections::{HashMap, HashSet};

use fluxer_proto::models::{Attachment, Embed, EmbedMedia, FavoriteMeme};
use fluxer_proto::{Message, Snowflake};

use super::actions::{self, Confirm, ForwardRequest, Forwards};
use super::known::Listed;
use super::port::{ClipboardWrite, FileDialog, MediaRef, MediaSaved};
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::effect::{ApiRequest, Effect};
use crate::event::{ApiResult, CoreEvent, MediaItem, UserAction};
use crate::ids::EffectId;
use crate::media_urls::{MediaProxyOptions, build_media_proxy_url};
use crate::messages::{MessageState, Messages};
use crate::social::ConfirmText;

/// The confirm's title and button (`DELETE_ATTACHMENT_DESCRIPTOR`).
pub const DELETE_ATTACHMENT: &str = "Delete attachment";
/// The confirm's body (`useDeleteAttachment.tsx:41-45`).
pub const DELETE_ATTACHMENT_BODY: &str = "Are you sure you want to delete this attachment? This action cannot be undone and will remove the attachment from this message.";
/// The saved media modal's title (`AddFavoriteMemeModal.tsx:17`).
pub const ADD_TO_SAVED_MEDIA: &str = "Add to saved media";
/// Toasts of `FavoriteMemeCommands.tsx:19-30`.
pub const ADDED_TO_SAVED_MEDIA: &str = "Added to saved media";
pub const REMOVED_FROM_SAVED_MEDIA: &str = "Removed from saved media";
/// Toasts of `MediaMenuData.tsx:140-165` and `CommonMessageDescriptors.ts:395`.
pub const COPYING_IMAGE: &str = "Copying image...";
pub const IMAGE_COPIED: &str = "Image copied to clipboard";
pub const URL_COPIED: &str = "URL copied to clipboard";
pub const LINK_COPIED: &str = "Link copied to clipboard";
/// The toasts of a save (#1211), followed by the file's name ([`saved_toast`]). New strings:
/// the original shows a download's end in the desktop shell's Downloads panel
/// (`NativeDownloads.tsx:54-72`, "Completed", "Failed"), which this client does not have.
pub const SAVED: &str = "Saved:";
pub const SAVED_TO_DOWNLOADS: &str = "Saved to Downloads:";
pub const COULD_NOT_SAVE: &str = "Could not save:";

/// The toast of a save's outcome: what happened and the file's name.
#[must_use]
pub fn saved_toast(outcome: &MediaSaved) -> String {
    let (what, name) = match outcome {
        MediaSaved::Saved { name } => (SAVED, name),
        MediaSaved::SavedToDownloads { name } => (SAVED_TO_DOWNLOADS, name),
        MediaSaved::Failed { name } => (COULD_NOT_SAVE, name),
    };
    format!("{what} {name}")
}

/// Attachment actions waiting for their answer (`app.chat.attachments`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachmentActions {
    /// The last toast to show; the next action replaces it.
    pub toast: Option<String>,
    /// How many toasts were put up ([`AttachmentActions::put_toast`]): the screen shows
    /// [`AttachmentActions::toast`] when this grows, so the same toast twice shows twice.
    pub toasts: u64,
    /// Saves on their way.
    saving: HashSet<EffectId>,
    /// Removals on their way, by request: the saved media item.
    removing: HashMap<EffectId, Snowflake>,
}

/// The "Add to saved media" modal's starting values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedMediaDraft {
    pub title: &'static str,
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub media: MediaItem,
    /// `deriveDefaultNameFromAttachment` / `deriveDefaultNameFromEmbedMedia`.
    pub name: String,
    /// The item's alt text, if it has one.
    pub alt_text: String,
    /// Already saved: the button removes it instead.
    pub favorited: bool,
}

/// One media item of a message, resolved.
#[derive(Clone, Copy)]
enum Item<'a> {
    Attachment(&'a Attachment),
    Embed(&'a Embed, &'a EmbedMedia),
}

impl<'a> Item<'a> {
    fn of(message: &'a Message, media: MediaItem) -> Option<Self> {
        match media {
            MediaItem::Attachment(id) => message
                .attachments
                .iter()
                .find(|attachment| attachment.id == id)
                .map(Item::Attachment),
            MediaItem::Embed(index) => {
                let embed = message.embeds.get(usize::try_from(index).ok()?)?;
                let media = embed
                    .video
                    .as_ref()
                    .or(embed.image.as_ref())
                    .or(embed.thumbnail.as_ref())?;
                Some(Item::Embed(embed, media))
            }
        }
    }

    fn content_hash(self) -> Option<&'a str> {
        match self {
            Item::Attachment(attachment) => attachment.content_hash.as_deref(),
            Item::Embed(_, media) => media.content_hash.as_deref(),
        }
        .filter(|hash| !hash.is_empty())
    }
}

/// The message as the server has it.
fn sent_message(
    messages: &Messages,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Option<&Message> {
    let record = messages
        .by_channel
        .get(&channel_id)?
        .items
        .get(&message_id)?;
    (record.state == MessageState::Sent).then_some(&record.message)
}

/// The saved media item with the same content (`FavoriteMemeUtils.findFavoritedMeme`).
fn saved_item<'m>(memes: &'m [FavoriteMeme], item: Item<'_>) -> Option<&'m FavoriteMeme> {
    let hash = item.content_hash()?;
    memes
        .iter()
        .find(|meme| meme.content_hash.as_deref() == Some(hash))
}

/// Whether the user may delete the attachments of this message: its author
/// (`canDeleteAttachmentUtil`).
#[must_use]
pub fn can_delete_attachment(app: &App, channel_id: Snowflake, message_id: Snowflake) -> bool {
    let Some(me) = app.session.user() else {
        return false;
    };
    sent_message(&app.messages, channel_id, message_id)
        .is_some_and(|message| message.author.id == me.id)
}

/// Whether this item is among the saved media (the filled star).
#[must_use]
pub fn is_favorited(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    media: MediaItem,
) -> bool {
    sent_message(&app.messages, channel_id, message_id)
        .and_then(|message| Item::of(message, media))
        .and_then(|item| saved_item(&app.chat.expressions.memes, item))
        .is_some()
}

/// What the "Add to saved media" modal starts with; `None` when the message or the item is
/// not known.
#[must_use]
pub fn saved_media_draft(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    media: MediaItem,
) -> Option<SavedMediaDraft> {
    let message = sent_message(&app.messages, channel_id, message_id)?;
    let item = Item::of(message, media)?;
    let (name, alt_text) = match item {
        Item::Attachment(attachment) => (
            attachment_name(attachment),
            attachment.description.clone().unwrap_or_default(),
        ),
        Item::Embed(embed, media) => (
            embed_name(embed, media),
            media.description.clone().unwrap_or_default(),
        ),
    };
    Some(SavedMediaDraft {
        title: ADD_TO_SAVED_MEDIA,
        channel_id,
        message_id,
        media,
        name,
        alt_text,
        favorited: saved_item(&app.chat.expressions.memes, item).is_some(),
    })
}

/// `deriveDefaultNameFromAttachment` (`FavoriteMemeUtils.ts:48-68`).
fn attachment_name(attachment: &Attachment) -> String {
    if let Some(title) = attachment
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        return title.to_owned();
    }
    if let Some(name) = cleaned_name(&attachment.filename) {
        return name;
    }
    if let Some(name) = url_name(&attachment.url) {
        return name;
    }
    type_name(attachment.content_type.as_deref())
}

/// `deriveDefaultNameFromEmbedMedia` (`FavoriteMemeUtils.ts:70-90`).
fn embed_name(embed: &Embed, media: &EmbedMedia) -> String {
    for text in [embed.title.as_deref(), media.description.as_deref()] {
        if let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) {
            return text.to_owned();
        }
    }
    if let Some(name) = url_name(&media.url) {
        return name;
    }
    type_name(media.content_type.as_deref())
}

/// The file name without its extension, `-` and `_` as spaces.
fn cleaned_name(filename: &str) -> Option<String> {
    let stem = match filename.rfind('.') {
        Some(dot) if dot > 0 => &filename[..dot],
        Some(_) => "",
        None => filename,
    };
    let cleaned = stem.replace(['-', '_'], " ");
    let cleaned = cleaned.trim();
    (!cleaned.is_empty()).then(|| cleaned.to_owned())
}

/// `extractFilenameFromUrl`.
fn url_name(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let last = url.path_segments()?.next_back()?.to_owned();
    cleaned_name(&last)
}

fn type_name(content_type: Option<&str>) -> String {
    let content_type = content_type.unwrap_or_default();
    if content_type.starts_with("image/gif") {
        "GIF"
    } else if content_type.starts_with("image/") {
        "Image"
    } else if content_type.starts_with("video/") {
        "Video"
    } else if content_type.starts_with("audio/") {
        "Audio"
    } else {
        "Media"
    }
    .to_owned()
}

/// The "Delete attachment" dialog's strings.
#[must_use]
pub fn confirm_text(confirm: &Confirm) -> Option<ConfirmText> {
    matches!(confirm, Confirm::DeleteAttachment { .. }).then(|| ConfirmText {
        title: DELETE_ATTACHMENT.to_owned(),
        body: DELETE_ATTACHMENT_BODY.to_owned(),
        confirm: DELETE_ATTACHMENT.to_owned(),
        cancel: "Cancel".to_owned(),
        danger: true,
        switch: None,
    })
}

/// The action that accepts the "Delete attachment" dialog.
#[must_use]
pub fn confirm_accept(confirm: &Confirm) -> Option<UserAction> {
    match confirm {
        Confirm::DeleteAttachment {
            channel_id,
            message_id,
            attachment_id,
        } => Some(UserAction::DeleteAttachment {
            channel_id: *channel_id,
            message_id: *message_id,
            attachment_id: *attachment_id,
            confirmed: true,
        }),
        _ => None,
    }
}

/// The base of a proxy URL without its size and format (`stripMediaProxyParams`).
pub(crate) fn strip_proxy_params(proxy: &str) -> Option<String> {
    let mut url = url::Url::parse(proxy).ok()?;
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(key, _)| {
            !matches!(
                key.as_ref(),
                "width" | "height" | "format" | "quality" | "animated"
            )
        })
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    if pairs.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(pairs);
    }
    Some(url.to_string())
}

/// The URLs an image copy tries, in order (`MediaMenuData.tsx:478-480`): the proxy as PNG,
/// the proxy, the original.
fn image_urls(proxy: Option<&str>, original: &str) -> Option<MediaRef> {
    let mut urls = Vec::new();
    if let Some(base) = proxy.filter(|p| !p.is_empty()).and_then(strip_proxy_params) {
        if let Some(png) = build_media_proxy_url(
            &base,
            &MediaProxyOptions {
                format: Some("png".to_owned()),
                ..MediaProxyOptions::default()
            },
        ) {
            urls.push(png.to_string());
        }
        urls.push(base);
    }
    if !original.is_empty() {
        urls.push(original.to_owned());
    }
    let mut urls = urls.into_iter();
    let url = urls.next()?;
    Some(MediaRef {
        url,
        fallbacks: urls.collect(),
    })
}

impl AttachmentActions {
    #[allow(
        clippy::too_many_arguments,
        reason = "the chat state this reducer shares, passed field by field"
    )]
    pub(crate) fn reduce(
        &mut self,
        confirm: &mut Option<Confirm>,
        forwards: &mut Forwards,
        memes: &[FavoriteMeme],
        listed: Listed<'_>,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::DeleteAttachment {
                channel_id,
                message_id,
                attachment_id,
                confirmed,
            }) => self.delete(
                confirm,
                (*channel_id, *message_id, *attachment_id),
                *confirmed,
                ctx,
                effects,
            ),
            CoreEvent::User(UserAction::FavoriteAttachment {
                channel_id,
                message_id,
                media,
                name,
                alt_text,
                tags,
            }) => self.favorite(
                memes,
                (*channel_id, *message_id, *media),
                name,
                alt_text.as_deref(),
                tags,
                ctx,
                effects,
            ),
            CoreEvent::User(UserAction::CopyAttachmentImage {
                channel_id,
                message_id,
                media,
            }) => self.copy(*channel_id, *message_id, *media, ctx, effects),
            CoreEvent::User(UserAction::ForwardAttachment {
                channel_id,
                message_id,
                media,
                destinations,
                comment,
            }) => {
                let Some(message) = sent_message(ctx.messages, *channel_id, *message_id) else {
                    return;
                };
                let (attachment_ids, embed_indices) = match (Item::of(message, *media), media) {
                    (Some(_), MediaItem::Attachment(id)) => (vec![*id], Vec::new()),
                    (Some(_), MediaItem::Embed(index)) => (Vec::new(), vec![*index]),
                    (None, _) => return,
                };
                let request = ForwardRequest {
                    channel_id: *channel_id,
                    message_id: *message_id,
                    destinations: destinations.clone(),
                    comment: comment.clone(),
                    attachment_ids,
                    embed_indices,
                };
                actions::forward(confirm, forwards, request, false, (ctx, listed), effects);
            }
            // "Download" (the hover button, the viewer, the media menu): the save dialog,
            // then the download, by the runtime (#1211). Which items may be downloaded (a
            // media channel's policy, an expired attachment) is the view's call, as the
            // original's; without a URL there is nothing to fetch.
            CoreEvent::User(UserAction::SaveAttachment { url, filename }) if !url.is_empty() => {
                effects.push(Effect::OpenFileDialog(FileDialog::SaveAttachment {
                    url: url.clone(),
                    filename: filename.clone(),
                }));
            }
            CoreEvent::MediaSave(outcome) => self.put_toast(saved_toast(outcome)),
            // The media menu's "Copy … link" (`copyMediaLinkToClipboard`): the original's URL.
            CoreEvent::User(UserAction::CopyMediaLink {
                channel_id,
                message_id,
                media,
            }) => {
                let url = sent_message(ctx.messages, *channel_id, *message_id)
                    .and_then(|message| crate::menus::media::media_file(message, *media))
                    .map(|file| file.url)
                    .filter(|url| !url.is_empty());
                if let Some(url) = url {
                    effects.push(Effect::Clipboard(ClipboardWrite::Text(url)));
                    self.put_toast(LINK_COPIED.to_owned());
                }
            }
            CoreEvent::Api(ApiResult::MemeSaved(_)) => {
                if let Some(id) = self.saving.iter().next().copied() {
                    self.saving.remove(&id);
                    self.put_toast(ADDED_TO_SAVED_MEDIA.to_owned());
                }
            }
            CoreEvent::Api(ApiResult::MemeDeleted { meme_id }) => {
                let before = self.removing.len();
                self.removing.retain(|_, removing| removing != meme_id);
                if self.removing.len() < before {
                    self.put_toast(REMOVED_FROM_SAVED_MEDIA.to_owned());
                }
            }
            CoreEvent::EffectFailed { id, .. } => {
                self.saving.remove(id);
                self.removing.remove(id);
            }
            _ => {}
        }
    }

    /// Puts up `text` as the toast.
    fn put_toast(&mut self, text: String) {
        self.toast = Some(text);
        self.toasts += 1;
    }

    fn delete(
        &mut self,
        confirm: &mut Option<Confirm>,
        (channel_id, message_id, attachment_id): (Snowflake, Snowflake, Snowflake),
        confirmed: bool,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(message) = sent_message(ctx.messages, channel_id, message_id) else {
            return;
        };
        if message.author.id != ctx.me.id
            || !message
                .attachments
                .iter()
                .any(|attachment| attachment.id == attachment_id)
        {
            tracing::debug!(%channel_id, %message_id, "not deleting: author only, known attachments");
            return;
        }
        if confirmed {
            *confirm = None;
            effects.api(ApiRequest::DeleteAttachment {
                channel_id,
                message_id,
                attachment_id,
            });
        } else {
            *confirm = Some(Confirm::DeleteAttachment {
                channel_id,
                message_id,
                attachment_id,
            });
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the action's fields, passed as they come"
    )]
    fn favorite(
        &mut self,
        memes: &[FavoriteMeme],
        (channel_id, message_id, media): (Snowflake, Snowflake, MediaItem),
        name: &str,
        alt_text: Option<&str>,
        tags: &[String],
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(item) =
            sent_message(ctx.messages, channel_id, message_id).and_then(|m| Item::of(m, media))
        else {
            return;
        };
        if let Some(meme) = saved_item(memes, item) {
            let id = effects.api(ApiRequest::DeleteMeme { meme_id: meme.id });
            self.removing.insert(id, meme.id);
            return;
        }
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let (attachment_id, embed_index) = match media {
            MediaItem::Attachment(id) => (Some(id), None),
            MediaItem::Embed(index) => (None, Some(index)),
        };
        let id = effects.api(ApiRequest::SaveMemeFromMessage {
            channel_id,
            message_id,
            attachment_id,
            embed_index,
            name: name.to_owned(),
            alt_text: alt_text
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned),
            tags: tags
                .iter()
                .map(|tag| tag.trim())
                .filter(|tag| !tag.is_empty())
                .map(str::to_owned)
                .collect(),
        });
        self.saving.insert(id);
    }

    fn copy(
        &mut self,
        channel_id: Snowflake,
        message_id: Snowflake,
        media: MediaItem,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(item) =
            sent_message(ctx.messages, channel_id, message_id).and_then(|m| Item::of(m, media))
        else {
            return;
        };
        let (content_type, image, original) = match item {
            Item::Attachment(attachment) => {
                let image = image_urls(Some(&attachment.proxy_url), &attachment.url);
                (
                    attachment.content_type.as_deref(),
                    image,
                    attachment.url.as_str(),
                )
            }
            Item::Embed(embed, media) => {
                // The still image of an embed, else its video's URL.
                match embed.image.as_ref().or(embed.thumbnail.as_ref()) {
                    Some(still) => (
                        Some(still.content_type.as_deref().unwrap_or("image/")),
                        image_urls(still.proxy_url.as_deref(), &still.url),
                        still.url.as_str(),
                    ),
                    None => (Some("video/"), None, media.url.as_str()),
                }
            }
        };
        let content_type = content_type.unwrap_or_default();
        if content_type.starts_with("image/")
            && let Some(image) = image
        {
            effects.push(Effect::Clipboard(ClipboardWrite::Image(image)));
            return;
        }
        if original.is_empty() {
            return;
        }
        effects.push(Effect::Clipboard(ClipboardWrite::Text(original.to_owned())));
        let media = content_type.starts_with("video/") || content_type.starts_with("audio/");
        self.put_toast(if media { URL_COPIED } else { LINK_COPIED }.to_owned());
    }
}
