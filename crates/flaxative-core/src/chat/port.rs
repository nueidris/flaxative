//! The types text chat adds to the store's ports (Text chat spec §6.3): files the user chose,
//! upload jobs and their progress, clipboard writes, file dialogs, and the small types the
//! new [`UserAction`](crate::UserAction)s carry.
//!
//! File contents never enter the store. A [`FileRef`] names a file (a path, a clipboard
//! image the runtime holds, or text the user pasted) and says what it is; the runtime reads
//! it when it carries out [`UploadCommand::Start`]. Neither a path nor file content is ever
//! printed by `Debug`, so effects and events can be logged.

use std::fmt;
use std::path::PathBuf;

use fluxer_proto::models::{
    EditThreadRequest, ForumLayout, ForumPostCreated, ForumSortOrder, SendMessageRequest,
    StartForumPost,
};
use fluxer_proto::{Message, ReactionEmoji, Snowflake, Timestamp};

use super::forums::ArchivedFilter;
use crate::error::CoreError;

/// A file the user chose to send, by reference (Text chat spec §4): no bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct FileRef {
    /// Unique among the files of this run; the runtime hands them out.
    pub id: u64,
    /// Where the runtime reads the content from.
    pub source: FileSource,
    /// The file name the server is told (the user may rename it before sending).
    pub name: String,
    /// In bytes.
    pub size: u64,
    /// The media type, from the extension or the content (`application/octet-stream` when
    /// unknown).
    pub content_type: String,
}

impl fmt::Debug for FileRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileRef")
            .field("id", &self.id)
            .field("source", &self.source)
            // A file's name can say who or what it is about: logs and test output show its
            // length only, as they show no path.
            .field("name", &format_args!("<{} chars>", self.name.chars().count()))
            .field("size", &self.size)
            .field("content_type", &self.content_type)
            .finish()
    }
}

/// Where a [`FileRef`]'s content is.
#[derive(Clone, PartialEq, Eq)]
pub enum FileSource {
    /// A file on disk (from the file dialog or a drop).
    Path(PathBuf),
    /// A clipboard image the runtime keeps under this handle.
    Clipboard(u64),
    /// Text that becomes a file: a paste over the message length limit (`message.txt`), or
    /// "Upload your message as a file".
    Text(String),
}

impl fmt::Debug for FileSource {
    /// Neither the path nor the text: they may say more about the user than the logs should.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(_) => f.write_str("Path(<hidden>)"),
            Self::Clipboard(handle) => f.debug_tuple("Clipboard").field(handle).finish(),
            Self::Text(text) => write!(f, "Text(<{} bytes>)", text.len()),
        }
    }
}

/// What the runtime does with message uploads, carried by
/// [`Effect::Upload`](crate::Effect::Upload).
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "one per message sent with files; `Start(UploadJobSpec)` is the agreed port shape"
)]
pub enum UploadCommand {
    /// Read the files and send the message with them. Progress and the outcome come back as
    /// [`CoreEvent::Upload`](crate::CoreEvent::Upload) with the job's nonce.
    Start(UploadJobSpec),
    /// Read the files and create the forum or media post with them (Text chat 39 emits it,
    /// Text chat 42 carries it out). Progress comes back as [`UploadEvent::Progress`], the
    /// post as [`UploadEvent::ForumPostDone`], a failure as [`UploadEvent::Failed`], all
    /// under the job's nonce.
    StartForumPost(ForumPostUploadSpec),
    /// Abort the job sent with `nonce`; nothing more is reported for it.
    Cancel { nonce: String },
}

/// One message send with files.
#[derive(Clone, Debug, PartialEq)]
pub struct UploadJobSpec {
    /// The message's nonce; names the job in [`UploadEvent`]s.
    pub nonce: String,
    pub channel_id: Snowflake,
    /// The message, with one [`AttachmentPayload`](fluxer_proto::models::AttachmentPayload)
    /// per file, in the order of `files`.
    pub request: SendMessageRequest,
    pub files: Vec<FileRef>,
    pub mode: UploadPath,
}

/// One forum or media post created with files (`POST /channels/{forum}/threads`, multipart
/// `payload_json` + `files[n]`, or the presigned flow with `upload_filename`).
#[derive(Clone, Debug, PartialEq)]
pub struct ForumPostUploadSpec {
    /// Names the job in [`UploadEvent`]s; the post itself has no nonce on the wire.
    pub nonce: String,
    pub forum_id: Snowflake,
    /// The post, with one [`AttachmentPayload`](fluxer_proto::models::AttachmentPayload) per
    /// file in `message.attachments`, in the order of `files`.
    pub request: StartForumPost,
    pub files: Vec<FileRef>,
    pub mode: UploadPath,
}

/// How the files travel (the discovery document's `features.presigned_attachment_uploads`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UploadPath {
    /// One multipart request: `payload_json` and `files[n]`.
    #[default]
    Multipart,
    /// Presigned URLs: presign, `PUT` each file (no auth), complete, then send.
    Presigned,
}

/// What the runtime reports about an upload job, carried by
/// [`CoreEvent::Upload`](crate::CoreEvent::Upload).
#[derive(Clone, Debug)]
pub enum UploadEvent {
    /// `sent` of `total` bytes are on their way.
    Progress {
        nonce: String,
        sent: u64,
        total: u64,
    },
    /// The message exists.
    Done {
        nonce: String,
        message: Box<Message>,
    },
    /// The job failed for good; the files stay with the draft for "Try again".
    Failed { nonce: String, error: CoreError },
    /// The forum or media post of an [`UploadCommand::StartForumPost`] exists.
    ForumPostDone {
        nonce: String,
        created: Box<ForumPostCreated>,
    },
}

/// Files the user chose, carried by [`CoreEvent::Files`](crate::CoreEvent::Files): from the
/// file dialog, a drop or a paste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilesPicked {
    pub purpose: FilePurpose,
    pub files: Vec<FileRef>,
}

/// What files were chosen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilePurpose {
    /// Attachments for the composer of this channel.
    Attach { channel_id: Snowflake },
    /// Dropped with Shift held: attach and send at once.
    AttachAndSend { channel_id: Snowflake },
    /// The icon of this group DM.
    GroupIcon { channel_id: Snowflake },
    /// The first message of a thread being started in `parent` (the create pane, #392).
    ThreadStarter { parent: Snowflake },
}

/// A file dialog to open, carried by [`Effect::OpenFileDialog`](crate::Effect::OpenFileDialog).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FileDialog {
    /// Pick files to attach in this channel; answered with [`FilesPicked`].
    Attach { channel_id: Snowflake },
    /// Choose where to save an attachment; the runtime downloads `url` there.
    SaveAttachment { url: String, filename: String },
    /// Pick an image for this group DM's icon; answered with [`FilesPicked`].
    GroupIcon { channel_id: Snowflake },
    /// Pick files for the first message of a thread being started in `parent` (the create
    /// pane's composer, #392); answered with [`FilesPicked`].
    ThreadStarter { parent: Snowflake },
}

/// How a [`FileDialog::SaveAttachment`] ended, carried by
/// [`CoreEvent::MediaSave`](crate::CoreEvent::MediaSave) (#1211). A cancelled dialog sends
/// nothing. Each name is a file name only, never a folder or a URL.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MediaSaved {
    /// Written where the user chose, as `name`.
    Saved { name: String },
    /// No save dialog could be shown: written into the Downloads folder as `name`.
    SavedToDownloads { name: String },
    /// The download or the write failed; `name` is the attachment's.
    Failed { name: String },
}

/// A clipboard write, carried by [`Effect::Clipboard`](crate::Effect::Clipboard).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardWrite {
    Text(String),
    /// The runtime downloads the image and puts it on the clipboard.
    Image(MediaRef),
}

/// Media the runtime fetches by URL (an attachment, an embed image).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct MediaRef {
    pub url: String,
    /// Tried in order when `url` cannot be fetched or decoded (Daily use 22a: the proxy
    /// without `format=png`, then the original, as `MediaMenuData.tsx:478-480`).
    pub fallbacks: Vec<String>,
}

/// Moves in the composer's autocomplete popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutocompleteAction {
    Up,
    Down,
    /// Choose the result at this index.
    Select(usize),
    /// Escape: close the popup until the trigger changes.
    Dismiss,
}

/// Where a picked emoji goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PickTarget {
    /// Into the composer of this channel: the selected channel's, or the thread's in the
    /// side panel (#621).
    Composer { channel_id: Snowflake },
    /// As a reaction to this message.
    Reaction {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// As the emoji of a poll answer in the create form.
    PollAnswer {
        channel_id: Snowflake,
        answer: usize,
    },
    /// Inserted into a poll question's text in the create form.
    PollQuestion { channel_id: Snowflake },
}

/// An emoji as the pickers and the composer name it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EmojiRef {
    /// A Unicode emoji, by its characters (with the skin tone applied).
    Unicode(String),
    /// A guild's custom emoji.
    Custom {
        id: Snowflake,
        name: String,
        animated: bool,
    },
}

impl EmojiRef {
    /// The emoji as a reaction names it.
    #[must_use]
    pub fn reaction_emoji(&self) -> ReactionEmoji {
        match self {
            Self::Unicode(surrogates) => ReactionEmoji {
                id: None,
                name: surrogates.clone(),
                animated: false,
            },
            Self::Custom { id, name, animated } => ReactionEmoji {
                id: Some(*id),
                name: name.clone(),
                animated: *animated,
            },
        }
    }
}

/// A GIF as the favourites keep it (the synced preferences' favourite GIF entries).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GifRef {
    /// The GIF's page URL, which is what a message sends.
    pub url: String,
    /// The media file.
    pub src: String,
    /// The media file through the instance's media proxy.
    pub proxy_src: String,
    pub width: u32,
    pub height: u32,
}

/// The views of the GIF picker.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum GifView {
    /// Favourites, Trending and the categories.
    #[default]
    Default,
    Trending,
    Favorites,
    /// The results of a category's search term.
    Category(String),
}

/// What "Copy" copies from a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CopyWhat {
    /// The message's text.
    Text,
    /// `{webapp}/channels/{guild|@me}/{channel}/{message}`.
    Link,
    /// The message id.
    Id,
    /// `{channel}-{message}`.
    IdPair,
}

pub use fluxer_proto::models::{SearchScope, SearchSortBy as SortBy, SearchSortOrder as SortOrder};

/// What the user did in the search bar or the results panel.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SearchAction {
    /// The query text changed.
    Edit(String),
    /// Enter: search for the query.
    Submit,
    /// Show this page of results (1-based).
    Page(u32),
    Sort(SortBy, SortOrder),
    Scope(SearchScope),
    /// Close the results panel.
    Close,
    /// "Clear" of the recent searches: forget those of the open channel's scope (its
    /// community, or the DM itself; `SearchHistory.clear`, #395).
    ClearRecent,
}

/// The tabs of the inbox popout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InboxTab {
    #[default]
    Bookmarks,
    Mentions,
}

/// One answer of `POST /attachments/refresh-urls`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RefreshedUrl {
    /// The URL asked about.
    pub original: String,
    /// Its new signed URL.
    pub url: String,
}

// Channel types (Text chat plan, Phase 5; spec §18). Text chat 38 lands them; Text chat 39
// and 40 give the forum, announcement and thread administration ones their behaviour.

/// Where a thread opens: the side panel next to its parent, or the full view (the thread
/// as the selected channel).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadOpenMode {
    Panel,
    Full,
}

/// The tabs of the thread browser (`ThreadBrowser.tsx`, `BrowserTab`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BrowserTab {
    #[default]
    Active,
    Archived,
    /// Archived private threads; only with `MANAGE_THREADS`.
    ArchivedPrivate,
}

/// What the user did in the thread browser.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ThreadBrowserAction {
    Tab(BrowserTab),
    /// The search text changed.
    Search(String),
    /// "Load more" (the next archived page).
    LoadMore,
}

/// A change to a thread from its menu or settings modal (`PATCH /channels/{thread}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadEdit {
    /// "Save" in the thread settings modal: the fields that changed.
    Settings(EditThreadRequest),
    /// "Close thread" (`archived: true`).
    Close,
    /// "Reopen thread" (`archived: false`).
    Reopen,
    /// "Lock thread" (`locked: true`, `MANAGE_THREADS`).
    Lock,
    Unlock,
}

/// A thread's notification level (`ThreadMemberFlags::{ALL_MESSAGES, ONLY_MENTIONS,
/// NO_MESSAGES}`; exactly one is set).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadNotifyLevel {
    AllMessages,
    OnlyMentions,
    NoMessages,
}

/// What the user did in a forum or media channel, its post cards or its new-post composer.
/// The forum is the selected channel unless the action names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForumAction {
    SetSort(ForumSortOrder),
    SetLayout(ForumLayout),
    /// The forum's archived-post filter (#780), remembered in the local settings.
    SetArchivedFilter(ArchivedFilter),
    /// Select or unselect a tag of the filter row.
    ToggleTag(Snowflake),
    ClearTags,
    /// The search box changed (debounced 300 ms).
    Search(String),
    ClearSearch,
    /// "Load older posts".
    LoadOlder,
    /// "Try again" after a failed list or search.
    Retry,
    /// "New post", with the search text as the title when there is one.
    OpenComposer {
        title: Option<String>,
    },
    CloseComposer,
    ComposerTitle(String),
    ComposerTags(Vec<Snowflake>),
    ComposerPreview(bool),
    /// "Post".
    SubmitPost,
    /// The default reaction of a post card, by post id.
    ToggleDefaultReaction(Snowflake),
    /// A reaction pill of a post card: adds the user's reaction with `emoji` to the post's
    /// starter message, or takes it back (#620).
    ToggleReaction {
        post: Snowflake,
        emoji: ReactionEmoji,
    },
    /// Follow (`true`) or unfollow a post: join or leave its thread.
    FollowPost(Snowflake, bool),
    /// Pin (`true`) or unpin a post (one pinned post per forum).
    PinPost(Snowflake, bool),
    EditPostTags {
        post_id: Snowflake,
        tags: Vec<Snowflake>,
    },
    CopyPostLink(Snowflake),
    /// These post cards are on screen (post data and unread counts are fetched for them).
    Visible {
        forum_id: Snowflake,
        post_ids: Vec<Snowflake>,
    },
}

/// The archived-thread lists of a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArchivedKind {
    /// `GET /channels/{id}/threads/archived/public`.
    Public,
    /// `GET /channels/{id}/threads/archived/private` (`MANAGE_THREADS`).
    Private,
    /// `GET /channels/{id}/users/@me/threads/archived/private`: the private threads the user
    /// is in.
    MinePrivate,
}

/// Where the next archived page starts: the public and private lists page by archive time,
/// the user's own private list by thread id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArchivedBefore {
    /// The `archive_timestamp` of the last thread of the previous page.
    Archived(Timestamp),
    /// The id of the last thread of the previous page ([`ArchivedKind::MinePrivate`]).
    Thread(Snowflake),
}

#[cfg(test)]
mod file_ref_debug {
    use super::*;

    /// A picked file's name never reaches a log or a test's output, only its length.
    #[test]
    fn debug_hides_the_name() {
        let file = FileRef {
            id: 7,
            source: FileSource::Clipboard(Default::default()),
            name: "tax return 2025.pdf".to_owned(),
            size: 1234,
            content_type: "application/pdf".to_owned(),
        };
        let debug = format!("{file:?}");
        assert!(!debug.contains("tax return"), "{debug}");
        assert!(debug.contains("<19 chars>"), "{debug}");
    }
}
