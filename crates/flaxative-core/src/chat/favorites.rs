//! Explicitly opened account library. One outstanding request per view.
//! Only the instance handles remote content, never the desktop client.
pub mod archive;
mod archive_metadata;
mod transfer;

use super::{ChatCtx, Effects, polls::permission_channel};
use crate::{ApiRequest, App, Channels, CoreError, EffectId, Guilds, voice::SoundBytes};
use fluxer_proto::{
    ChannelType, Message, Permissions, Snowflake,
    models::favorites::{Item, MessageSource, Page, SearchPage},
};
use std::{
    collections::{HashSet, VecDeque},
    fmt,
    sync::Arc,
};

pub const MAX_FILES: usize = 20;
pub const MAX_TAGS: usize = 1000;
const MAX_TAG_CHARS: usize = 30;
pub const FILE_BUDGET: usize = 25 * 1024 * 1024;
const MAX_LINKS: usize = 100;
pub const MAX_LINK_INPUT_BYTES: usize = 64 * 1024;
const MAX_ITEMS: usize = 500;

#[derive(Clone, PartialEq)]
pub enum Source {
    Link(String),
    File {
        name: String,
        mime: String,
        bytes: SoundBytes,
    },
}

#[derive(Clone)]
pub enum Request {
    Check,
    List {
        messages: bool,
        cursor: Option<Snowflake>,
    },
    Search {
        messages: bool,
        query: String,
        cursor: Option<String>,
    },
    Add(Source),
    ArchiveCreate(serde_json::Value),
    ArchiveRestore {
        id: Snowflake,
        name: String,
        mime: String,
        bytes: Arc<Vec<u8>>,
    },
    Edit {
        id: Snowflake,
        name: String,
        tags: Vec<String>,
    },
    Delete(Snowflake),
}

#[derive(Clone, Debug)]
pub enum Reply {
    Ready(bool),
    Page(Page),
    Search(SearchPage),
    Item(Item),
    ArchiveCreated(Item, bool),
    ArchiveRestored(Item, bool),
    Deleted,
}

#[derive(Clone, PartialEq)]
pub enum Action {
    Open,
    List(bool),
    More,
    Filter(String),
    Search,
    Links(EffectId, String),
    Files(EffectId, Vec<Source>, usize),
    BeginArchive(EffectId, ArchiveTicket),
    ArchivePicked(
        EffectId,
        ArchiveTicket,
        Result<Option<ArchiveReview>, &'static str>,
    ),
    CancelArchive(ArchiveTicket),
    ConfirmArchive(EffectId, ArchiveTicket),
    PickerUnavailable(EffectId),
    InvalidLinkFile(EffectId),
    InvalidArchiveSelection(EffectId),
    Import,
    Cancel,
    Edit(Snowflake),
    Name(String),
    Tag(String),
    AddTag,
    RemoveTag(usize),
    Save,
    ConfirmRemove,
    Remove,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Work {
    Check,
    Page(Option<Snowflake>),
    Search,
    Import,
    ArchiveCreate,
    ArchiveRestore(Snowflake),
    Edit(Snowflake),
    Delete(Snowflake),
}

#[derive(Clone, PartialEq)]
pub struct Editor {
    pub id: Snowflake,
    pub name: String,
    pub tags: Vec<String>,
    pub tag: String,
    pub confirming: bool,
}

/// The instance's results for the current filter text.
#[derive(Clone, Default, PartialEq)]
pub struct Found {
    items: Arc<Vec<Item>>,
    cursor: Option<String>,
    /// How many of the newest items were searched, when not all were.
    pub partial: Option<u64>,
}

/// The bookmarks an event is about, by what the event names.
#[derive(Clone, PartialEq)]
pub(super) enum Target {
    Items(Vec<Snowflake>),
    Messages(Vec<Snowflake>),
    Channel(Snowflake),
    Guild(Snowflake),
}

impl Target {
    fn covers(&self, item: &Item) -> bool {
        let source = item.source.as_ref();
        match self {
            Self::Items(ids) => ids.contains(&item.id),
            Self::Messages(ids) => source.is_some_and(|source| ids.contains(&source.message_id)),
            Self::Channel(id) => source.is_some_and(|source| source.channel_id == *id),
            Self::Guild(id) => source.is_some_and(|source| source.guild_id == Some(*id)),
        }
    }
}

/// What happened to bookmarks while an answer was on its way.
#[derive(Clone, PartialEq)]
enum Change {
    Put { item: Item, added: bool },
    Removed(Target),
    Withdrawn(Target),
}

/// A capability for one picker invocation, distinct even across identical account/view IDs.
#[derive(Clone, Default)]
pub struct ArchiveTicket(Arc<()>);

impl PartialEq for ArchiveTicket {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Keep all bytes in one allocation tree across event and store snapshots.
#[derive(Clone)]
pub struct ArchiveReview(pub Arc<archive::Review>);

impl PartialEq for ArchiveReview {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// File outcomes are separate from the number of favorites created.
#[derive(Clone, Default, PartialEq)]
pub struct ArchiveOutcomes {
    pub restored: usize,
    pub restore_failed: usize,
    pub unchanged: usize,
    pub removed: usize,
}

#[derive(Clone, Default, PartialEq)]
pub struct Library {
    pub view: Option<EffectId>,
    pub ready: bool,
    pub messages: bool,
    pub items: Arc<Vec<Item>>,
    pub editor: Option<Editor>,
    pub notice: String,
    pub filter: String,
    pub found: Option<Found>,
    /// The instance has no search route; the filter still covers the loaded items.
    pub unsearchable: bool,
    pub saved: usize,
    pub failed: usize,
    pub skipped: usize,
    pub total: usize,
    pub archive_outcomes: Option<ArchiveOutcomes>,
    cursor: Option<Snowflake>,
    pending: Option<(EffectId, Work)>,
    /// Since the pending request was sent, oldest first: its answer may be older.
    changes: Vec<Change>,
    queue: VecDeque<Source>,
    archive: Option<(ArchiveTicket, Option<ArchiveReview>)>,
    transfer: Option<transfer::Transfer>,
}

// The event log must never acquire pasted URLs, tags, file names or bytes.
macro_rules! private_debug {
    ($($t:ty),*) => {$(
        impl fmt::Debug for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($t), "(..)"))
            }
        }
    )*};
}
private_debug!(Library, Found, Action, Request, Source, Editor);
private_debug!(ArchiveTicket, ArchiveReview);

impl Library {
    pub fn can_pick_archive(&self, view: EffectId) -> bool {
        self.ready
            && self.view == Some(view)
            && !self.messages
            && !self.busy()
            && self.editor.is_none()
            && self.queue.is_empty()
            && self.archive.is_none()
    }

    pub fn archive_selection(&self) -> Option<(&ArchiveTicket, Option<&archive::Review>)> {
        self.archive
            .as_ref()
            .map(|(ticket, review)| (ticket, review.as_ref().map(|review| review.0.as_ref())))
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.transfer.is_some()
    }
    pub fn importing(&self) -> bool {
        matches!(self.pending, Some((_, Work::Import)))
    }
    pub fn staged(&self) -> usize {
        if self.transfer.is_some() {
            self.total.saturating_sub(self.archive_processed())
        } else {
            self.queue.len()
        }
    }

    pub fn archive_processed(&self) -> usize {
        self.saved + self.failed + self.skipped
    }
    pub fn more(&self) -> bool {
        match &self.found {
            Some(found) => found.cursor.is_some(),
            None => self.cursor.is_some(),
        }
    }
    pub fn query(&self) -> &str {
        self.filter.trim()
    }
    pub fn can_search(&self) -> bool {
        !self.unsearchable && !self.query().is_empty()
    }

    fn known(&self) -> impl Iterator<Item = &Item> {
        self.items
            .iter()
            .chain(self.found.iter().flat_map(|found| found.items.iter()))
    }

    fn lists(&mut self) -> impl Iterator<Item = &mut Vec<Item>> {
        std::iter::once(&mut self.items)
            .chain(self.found.as_mut().map(|found| &mut found.items))
            .map(Arc::make_mut)
    }

    pub fn item(&self, id: Snowflake) -> Option<&Item> {
        self.known().find(|item| item.id == id)
    }

    /// Loaded items matching the filter, then the instance's further results.
    pub fn shown(&self) -> Vec<&Item> {
        let query = self.query().to_lowercase();
        if query.is_empty() {
            return self.items.iter().collect();
        }
        let matches = |text: &str| text.to_lowercase().contains(&query);
        let mut shown: Vec<_> = self
            .items
            .iter()
            .filter(|item| {
                visible(item) && (matches(label(item)) || item.tags.iter().any(|tag| matches(tag)))
            })
            .collect();
        if let Some(found) = &self.found {
            let seen: HashSet<_> = shown.iter().map(|item| item.id).collect();
            shown.extend(
                found
                    .items
                    .iter()
                    .filter(|item| visible(item) && !seen.contains(&item.id)),
            );
        }
        shown
    }

    pub fn preview(&self) -> impl Iterator<Item = &str> {
        self.queue.iter().map(|source| match source {
            Source::Link(url) => url.as_str(),
            Source::File { name, .. } => name.as_str(),
        })
    }

    fn send(&mut self, request: Request, work: Work, effects: &mut Effects<'_>) {
        let id = effects.api(ApiRequest::Favorites(Box::new(request)));
        self.pending = Some((id, work));
        self.changes.clear();
    }

    fn note(&mut self, change: Change) {
        if self.transfer.is_some() && self.changes.len() >= MAX_ITEMS {
            // Dropping an intervening delete could authorize a stale file restore.
            self.leave_archive();
            return;
        }
        if self.pending.is_some() {
            self.changes.push(change);
        }
    }

    fn insert(&mut self, item: &Item) {
        let items = Arc::make_mut(&mut self.items);
        items.insert(0, item.clone());
        items.truncate(MAX_ITEMS);
        if items.len() == MAX_ITEMS {
            self.cursor = None;
        }
    }

    /// Takes in a bookmark the server sent; a new one goes on top of the open message list.
    pub(super) fn put(&mut self, item: &Item, added: bool) {
        self.note(Change::Put {
            item: item.clone(),
            added,
        });
        if self.item(item.id).is_some() {
            for items in self.lists() {
                if let Some(old) = items.iter_mut().find(|old| old.id == item.id) {
                    *old = item.clone();
                }
            }
            self.close_stale_editor();
        } else if added && self.ready && self.messages {
            self.insert(item);
        }
    }

    pub(super) fn remove(&mut self, target: Target) {
        if self.known().any(|item| target.covers(item)) {
            for items in self.lists() {
                items.retain(|item| !target.covers(item));
            }
            self.close_stale_editor();
        }
        self.changes
            .retain(|change| !matches!(change, Change::Put { item, .. } if target.covers(item)));
        self.note(Change::Removed(target));
    }

    /// The originals are gone or out of reach: their copies are no longer shown.
    pub(super) fn withdraw(&mut self, target: Target) {
        self.amend(|item| target.covers(item), withdraw_item);
        self.note(Change::Withdrawn(target));
    }

    /// Drops every copy the user is not known to be able to read now. Without access the
    /// bookmark is unavailable; when that can't be told, only the copy goes.
    pub(super) fn recheck(&mut self, ctx: &ChatCtx<'_>) {
        let may_read = |item: &Item| {
            let source = item.source.as_ref()?;
            access(ctx.me.id, ctx.guilds, ctx.channels, source)
        };
        self.amend(
            |item| item.kind == "message" && visible(item) && may_read(item) == Some(false),
            withdraw_item,
        );
        self.amend(
            |item| item.message.is_some() && may_read(item).is_none(),
            |item| item.message = None,
        );
    }

    /// Changes the affected items wherever they are held.
    fn amend(&mut self, affected: impl Fn(&Item) -> bool, change: impl Fn(&mut Item)) {
        for late in &mut self.changes {
            if let Change::Put { item, .. } = late
                && affected(item)
            {
                change(item);
            }
        }
        if self.known().any(&affected) {
            for item in self.lists().flatten() {
                if affected(item) {
                    change(item);
                }
            }
            self.close_stale_editor();
        }
    }

    fn close_stale_editor(&mut self) {
        let stale = |editor: &Editor| !self.item(editor.id).is_some_and(visible);
        if self.editor.as_ref().is_some_and(stale) {
            self.editor = None;
        }
    }

    /// Loads the open message list again; the media library is not affected.
    pub(super) fn resync(&mut self, effects: &mut Effects<'_>) {
        if self.ready && self.messages {
            self.editor = None;
            self.reload(effects);
        }
    }

    fn reload(&mut self, effects: &mut Effects<'_>) {
        self.found = None;
        self.items = Arc::default();
        self.cursor = None;
        self.notice.clear();
        self.list(None, effects);
    }

    fn list(&mut self, cursor: Option<Snowflake>, effects: &mut Effects<'_>) {
        self.send(
            Request::List {
                messages: self.messages,
                cursor,
            },
            Work::Page(cursor),
            effects,
        );
    }

    fn search(&mut self, effects: &mut Effects<'_>) {
        let request = Request::Search {
            messages: self.messages,
            query: self.query().to_owned(),
            cursor: self.found.as_ref().and_then(|found| found.cursor.clone()),
        };
        self.send(request, Work::Search, effects);
    }

    pub(super) fn act(&mut self, action: &Action, effects: &mut Effects<'_>) {
        if let Some(transfer) = &self.transfer {
            if matches!(action, Action::CancelArchive(id) if id == &transfer.ticket) {
                self.leave_archive();
            }
            return;
        }
        if let Some((ticket, review)) = &mut self.archive {
            match action {
                Action::CancelArchive(id) if id == ticket => {
                    self.archive = None;
                    self.notice.clear();
                }
                Action::ArchivePicked(view, id, result)
                    if Some(*view) == self.view && id == ticket && review.is_none() =>
                {
                    match result {
                        Ok(Some(selection)) => *review = Some(selection.clone()),
                        Ok(None) => self.archive = None,
                        Err(reason) => {
                            self.archive = None;
                            self.notice = (*reason).into();
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if matches!(action, Action::Cancel) {
            if self.importing() || !self.busy() {
                self.skipped += self.queue.len();
                self.queue.clear();
                self.notice = if self.importing() {
                    "Stopping after the current request."
                } else {
                    "Selection cleared."
                }
                .into();
            }
            return;
        }
        if self.busy() {
            return;
        }
        if matches!(action, Action::Open) && !self.ready {
            *self = Self::default();
            self.send(Request::Check, Work::Check, effects);
            self.view = self.pending.map(|(id, _)| id);
            return;
        }
        if !self.ready {
            return;
        }
        if let Some(edit) = &mut self.editor {
            let id = edit.id;
            match action {
                Action::Back => {
                    self.editor = None;
                    self.notice.clear();
                }
                Action::Name(value) => edit.name = value.chars().take(101).collect(),
                Action::Tag(value) => edit.tag = value.chars().take(31).collect(),
                Action::RemoveTag(index) if *index < edit.tags.len() => {
                    edit.tags.remove(*index);
                }
                Action::AddTag => {
                    let tag = edit.tag.trim();
                    if tag.is_empty()
                        || tag.chars().count() > MAX_TAG_CHARS
                        || edit.tags.len() >= MAX_TAGS
                    {
                        self.notice = "Use 1–30 characters per tag, up to 1,000 tags.".into();
                        return;
                    }
                    if !edit.tags.iter().any(|old| old.eq_ignore_ascii_case(tag)) {
                        edit.tags.push(tag.to_owned());
                    }
                    edit.tag.clear();
                    self.notice.clear();
                }
                Action::Save => {
                    let name = edit.name.trim();
                    if name.is_empty() || name.chars().count() > 100 || !edit.tag.trim().is_empty()
                    {
                        self.notice =
                            "Use a name of 1–100 characters. Add or clear the pending tag.".into();
                        return;
                    }
                    let request = Request::Edit {
                        id,
                        name: name.to_owned(),
                        tags: edit.tags.clone(),
                    };
                    self.send(request, Work::Edit(id), effects);
                }
                Action::ConfirmRemove if !self.messages => edit.confirming = true,
                Action::Remove if edit.confirming && !self.messages => {
                    self.send(Request::Delete(id), Work::Delete(id), effects)
                }
                _ => {}
            }
            return;
        }
        if !self.queue.is_empty() {
            if matches!(action, Action::Import) {
                self.next(effects);
            }
            return;
        }
        match action {
            Action::BeginArchive(view, ticket) if self.can_pick_archive(*view) => {
                self.notice.clear();
                self.archive = Some((ticket.clone(), None));
            }
            Action::Filter(query) => {
                self.filter = query.chars().take(100).collect();
                if self.found.take().is_some() {
                    self.notice.clear();
                }
            }
            Action::Search if self.can_search() => {
                self.found = None;
                self.search(effects);
            }
            Action::List(messages) => {
                self.filter.clear();
                self.messages = *messages;
                self.reload(effects);
            }
            Action::More if self.more() => {
                if self.found.is_some() {
                    self.search(effects);
                } else {
                    self.list(self.cursor, effects);
                }
            }
            Action::Edit(id) => {
                let editor = self
                    .item(*id)
                    .filter(|item| visible(item))
                    .map(|item| Editor {
                        id: *id,
                        name: item.name.clone().unwrap_or_default(),
                        tags: item.tags.clone(),
                        tag: String::new(),
                        confirming: false,
                    });
                if editor.is_some() {
                    self.notice.clear();
                    self.editor = editor;
                }
            }
            Action::Links(view, input) if Some(*view) == self.view && !self.messages => {
                if input.len() > MAX_LINK_INPUT_BYTES {
                    self.notice = "Paste at most 64 KiB at a time.".into();
                    return;
                }
                let mut seen: HashSet<_> = self
                    .known()
                    .filter_map(|item| item.url.as_deref().and_then(normalize))
                    .collect();
                let (links, mut skipped) = parse_links(&input);
                for url in links {
                    if self.queue.len() >= MAX_LINKS || !seen.insert(url.clone()) {
                        skipped += 1;
                    } else {
                        self.queue.push_back(Source::Link(url));
                    }
                }
                self.stage(skipped);
            }
            Action::PickerUnavailable(view) if Some(*view) == self.view => {
                self.notice = "File selection is unavailable.".into()
            }
            Action::InvalidLinkFile(view) if Some(*view) == self.view && !self.messages => {
                self.notice = "Choose a UTF-8 .txt link list up to 64 KiB.".into()
            }
            Action::InvalidArchiveSelection(view) if self.can_pick_archive(*view) => {
                self.notice = "Use Review Favorites ZIP and select one archive by itself.".into()
            }
            Action::Files(view, files, rejected) if Some(*view) == self.view && !self.messages => {
                if files.is_empty() && *rejected == 0 {
                    return;
                }
                let mut budget = FILE_BUDGET;
                for file in files.iter().take(MAX_FILES) {
                    let Source::File { name, mime, bytes } = file else {
                        continue;
                    };
                    if name.is_empty()
                        || !media_type(mime)
                        || bytes.is_empty()
                        || bytes.len() > budget
                    {
                        continue;
                    }
                    let duplicate=self.queue.iter().any(|old| {
                        matches!(old, Source::File {bytes: previous, ..} if previous == bytes)
                    });
                    if !duplicate {
                        budget -= bytes.len();
                        self.queue.push_back(file.clone());
                    }
                }
                self.stage(rejected.saturating_add(files.len() - self.queue.len()));
            }
            _ => {}
        }
    }

    fn stage(&mut self, skipped: usize) {
        self.archive_outcomes = None;
        self.skipped = skipped;
        self.total = self.queue.len();
        self.saved = 0;
        self.failed = 0;
        self.notice = if self.total == 0 {
            "No supported new items selected."
        } else {
            "Review the selection before uploading to your instance."
        }
        .into();
    }

    fn next(&mut self, effects: &mut Effects<'_>) {
        if let Some(source) = self.queue.pop_front() {
            self.notice.clear();
            self.send(Request::Add(source), Work::Import, effects);
        } else {
            self.notice = if self.saved + self.failed < self.total {
                "Import finished with skipped items."
            } else {
                "Import finished."
            }
            .into();
        }
    }

    fn take(&mut self, id: EffectId) -> Option<Work> {
        if self.pending?.0 != id {
            return None;
        }
        self.pending.take().map(|(_, work)| work)
    }

    pub(super) fn reply(&mut self, id: EffectId, reply: &Reply, effects: &mut Effects<'_>) {
        let Some(work) = self.take(id) else { return };
        let changes = std::mem::take(&mut self.changes);
        self.notice.clear();
        if matches!(work, Work::ArchiveCreate | Work::ArchiveRestore(_)) {
            self.archive_reply(work, reply, &changes, effects);
            return;
        }
        match (work, reply) {
            (Work::Check, Reply::Ready(true)) => {
                self.ready = true;
                self.list(None, effects);
            }
            (Work::Check, Reply::Ready(false)) => {
                self.notice = "Favorites is not ready on this instance. Try again later.".into()
            }
            (Work::Page(cursor), Reply::Page(page)) => {
                let full = append(&mut self.items, &page.items, self.messages, &changes);
                self.cursor = page
                    .next_cursor
                    .filter(|next| !full && Some(*next) != cursor);
                if full {
                    self.notice = "Showing the first 500 items.".into();
                }
            }
            (Work::Search, Reply::Search(page)) => {
                let found = self.found.get_or_insert_default();
                let full = append(&mut found.items, &page.items, self.messages, &changes);
                let next = page
                    .next_cursor
                    .clone()
                    .filter(|next| !full && found.cursor.as_ref() != Some(next));
                found.cursor = next;
                found.partial = page.partial.then_some(page.scanned);
                if full {
                    self.notice = "Showing the first 500 results.".into();
                }
            }
            (Work::Import, Reply::Item(item)) => {
                let items = Arc::make_mut(&mut self.items);
                if item.kind == "message" {
                    self.failed += 1;
                } else if let Some(old) = items.iter_mut().find(|old| old.id == item.id) {
                    *old = item.clone();
                    self.skipped += 1;
                } else {
                    self.insert(item);
                    self.saved += 1;
                }
                self.next(effects);
            }
            (Work::Edit(target), Reply::Item(item)) if item.id == target => {
                if let Some(item) = settle(item, &changes) {
                    for items in self.lists() {
                        if let Some(old) = items.iter_mut().find(|old| old.id == target) {
                            *old = item.clone();
                        }
                    }
                }
                self.editor = None;
            }
            (Work::Delete(target), Reply::Deleted) => {
                for items in self.lists() {
                    items.retain(|item| item.id != target);
                }
                self.editor = None;
            }
            _ => self.notice = "Unexpected Favorites response. Refresh the list.".into(),
        }
    }

    pub(super) fn fail(&mut self, id: EffectId, error: &CoreError, effects: &mut Effects<'_>) {
        let Some(work) = self.take(id) else { return };
        self.changes.clear();
        if matches!(work, Work::ArchiveCreate | Work::ArchiveRestore(_)) {
            self.archive_failure(work);
            if matches!(
                error,
                CoreError::Http {
                    status: 400 | 409 | 413 | 415 | 422,
                    ..
                }
            ) {
                self.advance_archive(effects);
                return;
            }
            self.stop_archive();
        }
        if work == Work::Search
            && matches!(
                error,
                CoreError::Http {
                    status: 404 | 405 | 501,
                    ..
                }
            )
        {
            self.unsearchable = true;
            self.found = None;
            self.notice =
                "This instance can't search Favorites. The filter covers loaded items.".into();
            return;
        }
        let denied = matches!(
            error,
            CoreError::Unauthorized
                | CoreError::Http {
                    status: 403 | 405,
                    ..
                }
        );
        let unavailable = matches!(work, Work::Check | Work::Page(_))
            && matches!(
                error,
                CoreError::Http {
                    status: 404 | 501,
                    ..
                }
            );
        if work == Work::Import {
            self.failed += 1;
            if matches!(
                error,
                CoreError::Http {
                    status: 400 | 409 | 413 | 415 | 422,
                    ..
                }
            ) {
                self.next(effects);
                return;
            }
            self.skipped += self.queue.len();
            self.queue.clear();
        }
        if denied || unavailable {
            self.ready = false;
            self.items = Arc::default();
            self.found = None;
            self.editor = None;
            self.notice = "Favorites unavailable for this account or instance. Bookmarks and saved media remain separate.".into();
        } else {
            self.notice = if matches!(error, CoreError::RateLimited { .. }) {
                "Rate limited. Wait before retrying."
            } else {
                "Request failed. Check the library before retrying."
            }
            .into();
        }
    }
}

/// Adds a page's new items of the open library. True once the list is full.
fn append(list: &mut Arc<Vec<Item>>, page: &[Item], messages: bool, changes: &[Change]) -> bool {
    let items = Arc::make_mut(list);
    let mut seen: HashSet<_> = items.iter().map(|item| item.id).collect();
    for item in page {
        if items.len() == MAX_ITEMS {
            break;
        }
        if (item.kind == "message") == messages && seen.insert(item.id) {
            items.extend(settle(item, changes));
        }
    }
    items.len() == MAX_ITEMS
}

/// An answer's item after what changed since the request; `None` once it was removed.
fn settle(item: &Item, changes: &[Change]) -> Option<Item> {
    let mut now = Some(item.clone());
    for change in changes {
        match change {
            Change::Put { item: new, added } if new.id == item.id => {
                if *added || now.is_some() {
                    now = Some(new.clone());
                }
            }
            Change::Removed(target) => now = now.filter(|item| !target.covers(item)),
            Change::Withdrawn(target) => {
                if let Some(item) = now.as_mut().filter(|item| target.covers(item)) {
                    withdraw_item(item);
                }
            }
            Change::Put { .. } => {}
        }
    }
    now
}

fn withdraw_item(item: &mut Item) {
    item.available = Some(false);
    item.message = None;
}

/// Whether the user may read the original now; `None` when the stores can't tell.
fn access(
    me: Snowflake,
    guilds: &Guilds,
    channels: &Channels,
    source: &MessageSource,
) -> Option<bool> {
    let channel = channels.by_id.get(&source.channel_id)?;
    let Some(guild_id) = channel.guild_id else {
        let private = matches!(
            channel.r#type,
            ChannelType::Dm | ChannelType::GroupDm | ChannelType::DmPersonalNotes
        );
        return (private && source.guild_id.is_none()).then_some(true);
    };
    let record = guilds.by_id.get(&guild_id)?;
    let parent = permission_channel(channels, channel)?;
    // Without the user's own member record `permissions_in` skips the role and member denies.
    let member = record.guild.owner_id == me || record.members.contains_key(&me);
    if record.unavailable
        || !member
        || parent.guild_id != Some(guild_id)
        || source.guild_id.is_some_and(|id| id != guild_id)
    {
        return None;
    }
    let granted = guilds.permissions_in(me, parent);
    if !granted.contains(Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY) {
        return Some(false);
    }
    let joined = channel.r#type != ChannelType::PrivateThread
        || channel.member.is_some()
        || granted.contains(Permissions::MANAGE_THREADS);
    joined.then_some(true)
}

/// Check current read access to a message source, using the same fail-closed rules
/// that gate cached bookmarked messages.
pub fn can_read_source(app: &App, channel_id: Snowflake, message_id: Snowflake) -> bool {
    let Some(me) = app.session.user().map(|user| user.id) else { return false; };
    let Some(channel) = app.channels.by_id.get(&channel_id) else { return false; };
    let source = MessageSource { guild_id: channel.guild_id, channel_id, message_id };
    access(me, &app.guilds, &app.channels, &source) == Some(true)
}

/// The copy of a bookmarked message, only while the user may read the original.
pub fn copy<'a>(app: &App, item: &'a Item) -> Option<&'a Message> {
    let (message, source) = (item.message.as_deref()?, item.source.as_ref()?);
    let me = app.session.user()?.id;
    (access(me, &app.guilds, &app.channels, source) == Some(true)).then_some(message)
}

pub fn label(item: &Item) -> &str {
    item.name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&item.kind)
}

pub fn visible(item: &Item) -> bool {
    if item.kind == "message" {
        item.readable()
    } else {
        item.status.as_deref() != Some("unavailable")
    }
}

pub fn media_type(mime: &str) -> bool {
    ["image/", "video/", "audio/"]
        .iter()
        .any(|prefix| mime.starts_with(prefix))
}

pub fn normalize(input: &str) -> Option<String> {
    if input.len() > 4096
        || input
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
        || !input.split_once("://").is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
        })
    {
        return None;
    }
    let url = url::Url::parse(input).ok()?;
    (url.host_str().is_some() && url.username().is_empty() && url.password().is_none())
        .then(|| url.to_string())
}

fn unwrap_bracketed(input: &str) -> Option<&str> {
    let bytes = input.as_bytes();
    if bytes.len() < 2 {
        return None;
    }
    let close = match bytes[0] {
        b'<' => b'>',
        b'[' => b']',
        b'(' => b')',
        b'"' => b'"',
        b'\'' => b'\'',
        _ => return None,
    };
    let interior = &bytes[1..bytes.len() - 1];
    // A repeated wrapper is ambiguous, not a single bracketed destination.
    (bytes[bytes.len() - 1] == close
        && !interior.contains(&bytes[0])
        && !interior.contains(&close))
        .then(|| &input[1..input.len() - 1])
}

/// Removes a comma or semicolon only when it follows a complete bracketed link.
fn strip_bracket_separator(input: &str) -> &str {
    for separator in [',', ';'] {
        if let Some(candidate) = input.strip_suffix(separator)
            && unwrap_bracketed(candidate).is_some()
        {
            return candidate;
        }
    }
    input
}

/// Parse whitespace-separated links and links separated outside matching brackets.
/// A scheme inside a URL query or fragment remains part of that URL.
fn parse_links(input: &str) -> (Vec<String>, usize) {
    let mut links = Vec::new();
    let mut skipped = 0;

    for token in input.split_whitespace() {
        let token = strip_bracket_separator(token);
        let candidate = unwrap_bracketed(token).unwrap_or(token);
        if let Some(url) = normalize(candidate) {
            links.push(url);
        } else {
            skipped += 1;
        }
    }

    (links, skipped)
}

#[cfg(test)]
mod saved_link_tests {
    use super::parse_links;

    #[test]
    fn keeps_nested_schemes_in_query_and_fragment() {
        let (links, skipped) = parse_links(
            "https://example.test/?next=https://other.test/a \
             https://example.test/#next=https://other.test/a",
        );
        assert_eq!(
            links,
            vec![
                "https://example.test/?next=https://other.test/a".to_owned(),
                "https://example.test/#next=https://other.test/a".to_owned(),
            ]
        );
        assert_eq!(skipped, 0);
    }

    #[test]
    fn parses_bracketed_comma_and_semicolon_separators() {
        let (links, skipped) = parse_links(
            "See <https://example.test/a>, <https://example.test/b>; \
             https://example.test/c",
        );
        assert_eq!(
            links,
            vec![
                "https://example.test/a".to_owned(),
                "https://example.test/b".to_owned(),
                "https://example.test/c".to_owned(),
            ]
        );
        assert_eq!(skipped, 1);
    }

    #[test]
    fn malformed_or_adjacent_wrappers_do_not_fabricate_links() {
        let (links, skipped) = parse_links("<https://a.test>,<https://b.test> [https://a.test][https://b.test] https://ok.test/");
        assert_eq!(links, vec!["https://ok.test/"]);
        assert_eq!(skipped, 2);
    }

    #[test]
    fn whitespace_separates_links_without_trimming_url_punctuation() {
        let (links, skipped) = parse_links(
            "https://example.test/?q=one, https://example.test/#tag?",
        );
        assert_eq!(
            links,
            vec![
                "https://example.test/?q=one,".to_owned(),
                "https://example.test/#tag?".to_owned(),
            ]
        );
        assert_eq!(skipped, 0);
    }

    #[test]
    fn does_not_split_ambiguous_unbracketed_concatenation() {
        let (links, skipped) =
            parse_links("https://example.test/a,https://other.test/b");
        assert_eq!(
            links,
            vec!["https://example.test/a,https://other.test/b".to_owned()]
        );
        assert_eq!(skipped, 0);
    }

    #[test]
    fn rejects_non_web_schemes_and_bad_hosts() {
        let (links, skipped) = parse_links("ftp://example.test https:// https://good.test");
        assert_eq!(links, vec!["https://good.test/".to_owned()]);
        assert_eq!(skipped, 2);
    }
}
