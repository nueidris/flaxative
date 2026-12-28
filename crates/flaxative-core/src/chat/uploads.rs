//! Message sends with files (Text chat spec §6.2 "Uploads", §3.3): the upload tray of each
//! composer, why files were refused, and the jobs on their way with their progress.
//!
//! Files are checked when they are added, as the original's `handleFileUpload`
//! (`fork:fluxer_app/src/features/messaging/utils/FileUploadUtils.ts`): the user may attach
//! files here (`ATTACH_FILES`, always in a DM), then the count (all refused when the tray
//! would hold more than `max_attachments_per_message`), then the size (all refused when one
//! is over `max_attachment_file_size`). They are uploaded on send:
//! [`Composers::send_with_files`] turns the draft into an [`UploadJob`], and the runtime's
//! [`UploadEvent`]s move it on. A failed job keeps its files for "Try again"
//! ([`UserAction::RetrySend`]); a cancelled one puts them back in the draft. A cancel can
//! cross the answer (the request had already gone through): when the message (or forum
//! post) turns out to exist after all, what the cancel put back leaves the draft again, so
//! the files are not sent twice (#336).
//!
//! The pending message of a job is a record of [`Messages`](crate::Messages) under the
//! job's nonce; this module keeps the job and its progress.
//!
//! "Send file messages in order" (the synced `sequential_file_send`, Settings spec §12,
//! `MessageCommands.tsx:707-736`): while it is on, a channel's sends with files go one after
//! another in the order they were made. A job waits (its message shows, its upload is not
//! started) while an earlier one of the same channel is on its way, and starts when that
//! one is accepted (`UploadEvent::Done`, or the gateway's echo), fails, is cancelled or its
//! channel goes; "Try again" queues behind the ones on their way. Other channels do not
//! wait. Turning it off starts every waiting job.

use std::collections::{HashMap, VecDeque};

use fluxer_proto::{GatewayEvent, Message, Permissions, Snowflake};

use super::actions::Confirm;
use super::composer::{Accepted, ComposerEnv, Composers, Draft, PendingAttachment};
use super::port::{
    FileDialog, FilePurpose, FileRef, FileSource, FilesPicked, ForumPostUploadSpec, UploadCommand,
    UploadEvent, UploadJobSpec,
};
use super::state::resolve_limits;
use super::voice_note::{VoiceNoteCommand, VoiceNoteFile};
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::effect::Effect;
use crate::event::{CoreEvent, UserAction};

/// The prefix that marks a spoiler in a file name (`CloudUpload.createAttachments`).
pub(crate) const SPOILER_PREFIX: &str = "SPOILER_";
/// The name of text that becomes a file (`FileUploadUtils.convertTextToFile`).
const TEXT_FILE_NAME: &str = "message.txt";
const TEXT_FILE_TYPE: &str = "text/plain";
/// Ids of the files this module makes from text have the top bit set, so they never meet
/// the ids the runtime hands out (which count up from small numbers).
const TEXT_FILE_IDS: u64 = 1 << 63;
/// How many cancelled sends are remembered for a late answer ([`Uploads::cancelled`]): the
/// runtime reports nothing for a cancel that stopped its job, so the oldest are forgotten.
const CANCELLED_KEPT: usize = 16;
/// `AttachmentEditModal`: file name and alt text lengths.
const MAX_FILENAME_CHARS: usize = 512;
const MAX_DESCRIPTION_CHARS: usize = 4096;

/// The upload jobs and the last refusal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Uploads {
    /// In-flight or failed sends with files, by nonce.
    pub jobs: HashMap<String, UploadJob>,
    /// Why the last files were not added, for the modals; cleared by the next files that
    /// are added, and by `UserAction::DismissUploadRefusal` (the modal closed).
    pub refusal: Option<UploadRefusal>,
    /// How many files were made from text in this session (for their ids).
    text_files: u64,
    /// The messages of jobs started during the current event, until the store shows them.
    started_messages: Vec<Message>,
    /// Forum and media posts created with files (Text chat 39), by nonce. A failed or
    /// cancelled one puts its draft back in the forum's composer at once.
    pub forum_posts: HashMap<String, ForumPostJob>,
    /// The jobs of each channel waiting for the one on its way ("Send file messages in
    /// order"), oldest first, by nonce; their upload is not started yet.
    waiting: HashMap<Snowflake, VecDeque<String>>,
    /// Sends cancelled while their request was on its way, oldest first: (nonce, the
    /// channel or forum whose draft got them back, the draft as it was sent). A late
    /// `Done`, `ForumPostDone` or echo takes back what the cancel restored (#336); a late
    /// `Failed` forgets it.
    cancelled: VecDeque<(String, Snowflake, Draft)>,
}

/// A forum or media post created with files (`POST /channels/{forum}/threads`).
#[derive(Clone, Debug, PartialEq)]
pub struct ForumPostJob {
    pub nonce: String,
    pub forum_id: Snowflake,
    /// Bytes sent so far.
    pub sent: u64,
    /// Bytes to send in all.
    pub total: u64,
    /// What the runtime was asked to do.
    pub spec: ForumPostUploadSpec,
    /// The body draft as it was sent (text, files in tray order); a failure or a cancel puts
    /// it back.
    pub draft: Draft,
}

/// One send with files.
#[derive(Clone, Debug, PartialEq)]
pub struct UploadJob {
    pub nonce: String,
    pub channel_id: Snowflake,
    pub files: Vec<FileRef>,
    /// Bytes sent so far.
    pub sent: u64,
    /// Bytes to send in all.
    pub total: u64,
    pub state: UploadState,
    /// What the runtime was asked to do; "Try again" asks it again.
    pub spec: UploadJobSpec,
    /// The draft as it was sent (text, reply, files in tray order, sticker); a cancel puts it
    /// back.
    pub draft: Draft,
    /// A voice message's encoded file (spec §9.2): kept for "Try again"; deleted once the
    /// message is sent, the upload cancelled, the failed message dismissed, or at logout.
    /// `None` for every other send.
    pub voice: Option<VoiceNoteFile>,
}

/// Where an [`UploadJob`] is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UploadState {
    #[default]
    Uploading,
    /// Failed; "Try again" starts it again with the same files.
    Failed,
}

/// Why files were not added to the tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UploadRefusal {
    /// A file is over the resolved attachment size limit, in bytes.
    TooLarge { max: u64 },
    /// More files than a message may carry.
    TooMany { max: u32 },
    /// The user may not attach files here (`ATTACH_FILES`).
    NoPermission,
}

impl Uploads {
    /// Files added, moved, edited and removed; text made a file; sends with files, their
    /// progress, outcome, retry and cancel.
    pub(crate) fn reduce(
        &mut self,
        composers: &mut Composers,
        event: &CoreEvent,
        env: &ComposerEnv<'_>,
        confirm: &mut Option<Confirm>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx;
        match event {
            CoreEvent::User(action) => self.on_user(composers, action, ctx, effects),
            CoreEvent::Files(FilesPicked { purpose, files }) => match *purpose {
                FilePurpose::Attach { channel_id } => {
                    self.add(composers, channel_id, files.clone(), ctx);
                }
                // A send as Enter's: slowmode, the length limit, the token warning and the
                // `@everyone` confirm apply (#355).
                FilePurpose::AttachAndSend { channel_id } => {
                    if self.add(composers, channel_id, files.clone(), ctx) {
                        if ctx.legacy_send {
                            composers.send_with_files(
                                channel_id,
                                &env.rules(channel_id),
                                ctx,
                                effects,
                            );
                        } else {
                            composers.send(channel_id, Accepted::Nothing, env, confirm, effects);
                        }
                    }
                }
                FilePurpose::GroupIcon { .. } | FilePurpose::ThreadStarter { .. } => {}
            },
            CoreEvent::Upload(event) => self.on_upload(composers, event, effects),
            CoreEvent::Gateway(GatewayEvent::MessageCreate(message)) => {
                // The echo of a job's message may come before the runtime's answer.
                if message.author.id == ctx.me.id
                    && let Some(nonce) = &message.nonce
                {
                    if let Some(job) = self.jobs.remove(nonce) {
                        delete_voice_file(job, effects);
                    }
                    self.sent_after_cancel(composers, nonce, effects);
                }
            }
            CoreEvent::Gateway(GatewayEvent::ChannelDelete(channel)) => {
                let gone: Vec<String> = self
                    .jobs
                    .iter()
                    .filter(|(_, job)| job.channel_id == channel.id)
                    .map(|(nonce, _)| nonce.clone())
                    .collect();
                for nonce in gone {
                    if let Some(job) = self.jobs.remove(&nonce) {
                        delete_voice_file(job, effects);
                    }
                }
                self.forum_posts.retain(|_, job| job.forum_id != channel.id);
            }
            _ => {}
        }
        for started in composers.started.drain(..) {
            let (nonce, channel_id) = (started.job.nonce.clone(), started.job.channel_id);
            self.jobs.insert(nonce.clone(), started.job);
            self.started_messages.push(started.message);
            self.waiting.entry(channel_id).or_default().push_back(nonce);
        }
        self.start_due(ctx.sequential_file_send, ctx, effects);
    }

    /// Starts the waiting jobs that may go: all of them while sends are not ordered, else
    /// a channel's oldest one once none of that channel is on its way.
    fn start_due(&mut self, in_order: bool, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        let jobs = &mut self.jobs;
        self.waiting.retain(|channel_id, queue| {
            queue.retain(|nonce| {
                jobs.get(nonce)
                    .is_some_and(|job| job.state == UploadState::Uploading)
            });
            loop {
                let busy = in_order
                    && jobs.values().any(|job| {
                        job.channel_id == *channel_id
                            && job.state == UploadState::Uploading
                            && !queue.contains(&job.nonce)
                    });
                if busy {
                    break;
                }
                let Some(nonce) = queue.pop_front() else {
                    break;
                };
                if let Some(job) = jobs.get_mut(&nonce) {
                    // Waiting/retried requests may have been prepared before the
                    // target's webhook identity was known. This is the last reducer
                    // boundary before the runtime owns the request.
                    if let Some(reply) = job.draft.reply.as_mut() {
                        reply.recheck_known_target(ctx, job.channel_id);
                        if !reply.can_mention
                            && let Some(mentions) = job.spec.request.allowed_mentions.as_mut()
                        {
                            mentions.replied_user = false;
                        }
                    }
                    effects.push(Effect::Upload(UploadCommand::Start(job.spec.clone())));
                }
            }
            !queue.is_empty()
        });
    }

    /// Whether `nonce`'s job waits for an earlier one of its channel.
    fn is_waiting(&self, nonce: &str) -> bool {
        self.waiting
            .values()
            .any(|queue| queue.iter().any(|waiting| waiting == nonce))
    }

    /// Starts the upload job of a forum or media post with files (Text chat 39): the draft
    /// goes with it.
    pub(crate) fn start_forum_post(
        &mut self,
        spec: ForumPostUploadSpec,
        draft: Draft,
        effects: &mut Effects<'_>,
    ) {
        effects.push(Effect::Upload(UploadCommand::StartForumPost(spec.clone())));
        let total = spec.files.iter().map(|file| file.size).sum();
        self.forum_posts.insert(
            spec.nonce.clone(),
            ForumPostJob {
                nonce: spec.nonce.clone(),
                forum_id: spec.forum_id,
                sent: 0,
                total,
                spec,
                draft,
            },
        );
    }

    /// The messages of the jobs started by the current event, for
    /// [`Messages::show_upload`](crate::Messages).
    pub(crate) fn take_started_messages(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.started_messages)
    }

    fn on_user(
        &mut self,
        composers: &mut Composers,
        action: &UserAction,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::AddFiles { channel_id, files } => {
                self.add(composers, *channel_id, files.clone(), ctx);
            }
            UserAction::OpenFileDialog(dialog @ FileDialog::Attach { .. }) => {
                effects.push(Effect::OpenFileDialog(dialog.clone()));
            }
            UserAction::RemoveAttachment { channel_id, index } => {
                if let Some(draft) = composers.by_channel.get_mut(channel_id)
                    && *index < draft.attachments.len()
                {
                    draft.attachments.remove(*index);
                }
            }
            UserAction::MoveAttachment {
                channel_id,
                from,
                to,
            } => {
                if let Some(draft) = composers.by_channel.get_mut(channel_id)
                    && *from < draft.attachments.len()
                {
                    let attachment = draft.attachments.remove(*from);
                    let to = (*to).min(draft.attachments.len());
                    draft.attachments.insert(to, attachment);
                }
            }
            UserAction::SetAttachmentSpoiler {
                channel_id,
                index,
                spoiler,
            } => {
                if let Some(attachment) = attachment_mut(composers, *channel_id, *index) {
                    attachment.spoiler = *spoiler;
                }
            }
            UserAction::EditAttachment {
                channel_id,
                index,
                filename,
                description,
                spoiler,
            } => {
                if let Some(attachment) = attachment_mut(composers, *channel_id, *index) {
                    edit(attachment, filename, description.as_deref(), *spoiler);
                }
            }
            UserAction::DismissUploadRefusal => self.refusal = None,
            // The draft changed: its save is scheduled as an edit's (#355).
            UserAction::PasteLongText { channel_id } => {
                if self.text_to_file(composers, *channel_id, ctx) {
                    composers.schedule_save(effects);
                }
            }
            // The job goes again behind the channel's waiting ones (`start_due`).
            UserAction::RetrySend { nonce } => {
                if let Some(job) = self.jobs.get_mut(nonce)
                    && job.state == UploadState::Failed
                {
                    job.state = UploadState::Uploading;
                    job.sent = 0;
                    self.waiting
                        .entry(job.channel_id)
                        .or_default()
                        .push_back(nonce.clone());
                }
            }
            UserAction::CancelUpload { nonce } => {
                if let Some(job) = self.forum_posts.remove(nonce) {
                    effects.push(Effect::Upload(UploadCommand::Cancel {
                        nonce: nonce.clone(),
                    }));
                    self.remember_cancel(nonce, job.forum_id, &job.draft);
                    restore_draft(composers, job.forum_id, job.draft);
                    return;
                }
                let waiting = self.is_waiting(nonce);
                if let Some(job) = self.jobs.remove(nonce) {
                    // A job still waiting was never started: nothing to abort.
                    if job.state == UploadState::Uploading && !waiting {
                        effects.push(Effect::Upload(UploadCommand::Cancel {
                            nonce: nonce.clone(),
                        }));
                        self.remember_cancel(nonce, job.channel_id, &job.draft);
                    }
                    // A voice message never lands in the draft as an ordinary attachment:
                    // its file is deleted instead (spec §9.2).
                    if job.voice.is_some() {
                        delete_voice_file(job, effects);
                    } else {
                        restore(composers, job);
                    }
                }
            }
            // "Delete" on a failed message that never reached the server: its job goes too
            // (Decision 7), and a voice message's file with it.
            UserAction::DeleteMessage { message_id, .. } => {
                let nonce = message_id.to_string();
                if self
                    .jobs
                    .get(&nonce)
                    .is_some_and(|job| job.state == UploadState::Failed)
                    && let Some(job) = self.jobs.remove(&nonce)
                {
                    delete_voice_file(job, effects);
                }
            }
            _ => {}
        }
    }

    fn on_upload(
        &mut self,
        composers: &mut Composers,
        event: &UploadEvent,
        effects: &mut Effects<'_>,
    ) {
        match event {
            UploadEvent::Progress { nonce, sent, total }
                if self.forum_posts.contains_key(nonce) =>
            {
                if let Some(job) = self.forum_posts.get_mut(nonce) {
                    if *total > 0 {
                        job.total = *total;
                    }
                    job.sent = (*sent).min(job.total);
                }
            }
            UploadEvent::Failed { nonce, .. } if self.forum_posts.contains_key(nonce) => {
                if let Some(job) = self.forum_posts.remove(nonce) {
                    restore_draft(composers, job.forum_id, job.draft);
                    composers.schedule_save(effects);
                }
            }
            UploadEvent::Progress { nonce, sent, total } => {
                if let Some(job) = self.jobs.get_mut(nonce)
                    && job.state == UploadState::Uploading
                {
                    if *total > 0 {
                        job.total = *total;
                    }
                    job.sent = (*sent).min(job.total);
                }
            }
            UploadEvent::Done { nonce, .. } => {
                if let Some(job) = self.jobs.remove(nonce) {
                    delete_voice_file(job, effects);
                }
                self.sent_after_cancel(composers, nonce, effects);
            }
            UploadEvent::Failed { nonce, .. } => {
                if let Some(job) = self.jobs.get_mut(nonce) {
                    job.state = UploadState::Failed;
                }
                // The cancel won after all: the restored draft is right.
                self.cancelled.retain(|(cancelled, ..)| cancelled != nonce);
            }
            UploadEvent::ForumPostDone { nonce, .. } => {
                self.forum_posts.remove(nonce);
                self.sent_after_cancel(composers, nonce, effects);
            }
        }
    }

    /// Logout (spec §9.2): every voice message's file goes with its job; the jobs
    /// themselves go with the account's chat state.
    pub(crate) fn delete_voice_files(&mut self, effects: &mut Effects<'_>) {
        for (_, job) in self.jobs.drain() {
            delete_voice_file(job, effects);
        }
    }

    /// Remembers a send cancelled while its request was on its way, for a late answer.
    fn remember_cancel(&mut self, nonce: &str, channel_id: Snowflake, draft: &Draft) {
        if self.cancelled.len() >= CANCELLED_KEPT {
            self.cancelled.pop_front();
        }
        self.cancelled
            .push_back((nonce.to_owned(), channel_id, draft.clone()));
    }

    /// `nonce`'s message (or post) exists although its send was cancelled: what the cancel
    /// put back leaves the draft (#336).
    fn sent_after_cancel(
        &mut self,
        composers: &mut Composers,
        nonce: &str,
        effects: &mut Effects<'_>,
    ) {
        let Some(at) = self
            .cancelled
            .iter()
            .position(|(cancelled, ..)| cancelled == nonce)
        else {
            return;
        };
        let Some((_, channel_id, sent)) = self.cancelled.remove(at) else {
            return;
        };
        unrestore_draft(composers, channel_id, &sent);
        composers.schedule_save(effects);
    }

    /// Adds `files` to the tray of `channel_id` if they may all go there; otherwise records
    /// why not. Returns whether they were added.
    fn add(
        &mut self,
        composers: &mut Composers,
        channel_id: Snowflake,
        files: Vec<FileRef>,
        ctx: &ChatCtx<'_>,
    ) -> bool {
        if files.is_empty() {
            return false;
        }
        let present = composers
            .by_channel
            .get(&channel_id)
            .map_or(0, |draft| draft.attachments.len());
        match refusal(channel_id, present, &files, ctx) {
            Ok(()) => {}
            Err(Some(refusal)) => {
                self.refusal = Some(refusal);
                return false;
            }
            Err(None) => return false,
        }
        self.refusal = None;
        let draft = composers.draft(channel_id);
        draft
            .attachments
            .extend(files.into_iter().map(pending_attachment));
        true
    }

    /// The draft's text becomes `message.txt` at the end of the tray and leaves the composer
    /// (`convertTextToFile`): for text pasted over the length limit and for "Upload your
    /// message as a file". Blank text stays where it is. Returns whether it moved.
    fn text_to_file(
        &mut self,
        composers: &mut Composers,
        channel_id: Snowflake,
        ctx: &ChatCtx<'_>,
    ) -> bool {
        let Some(draft) = composers.by_channel.get(&channel_id) else {
            return false;
        };
        if draft.text.trim().is_empty() {
            return false;
        }
        let file = FileRef {
            id: TEXT_FILE_IDS | self.text_files,
            source: FileSource::Text(draft.text.clone()),
            name: TEXT_FILE_NAME.to_owned(),
            size: draft.text.len() as u64,
            content_type: TEXT_FILE_TYPE.to_owned(),
        };
        if !self.add(composers, channel_id, vec![file], ctx) {
            return false;
        }
        self.text_files = self.text_files.wrapping_add(1) & !TEXT_FILE_IDS;
        if let Some(draft) = composers.by_channel.get_mut(&channel_id) {
            draft.text.clear();
            draft.cursor = 0;
            draft.mentions.clear();
        }
        true
    }
}

/// Whether `files` may join the `present` ones of `channel_id`; `Err(None)` for a channel
/// the client does not know.
fn refusal(
    channel_id: Snowflake,
    present: usize,
    files: &[FileRef],
    ctx: &ChatCtx<'_>,
) -> Result<(), Option<UploadRefusal>> {
    let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
        tracing::debug!(%channel_id, "not attaching files to an unknown channel");
        return Err(None);
    };
    // `canAttachFilesInChannel`: private channels always (`permissions_in` gives a DM
    // everything).
    if !ctx
        .guilds
        .permissions_in(ctx.me.id, channel)
        .contains(Permissions::ATTACH_FILES)
    {
        return Err(Some(UploadRefusal::NoPermission));
    }
    let limits = resolve_limits(ctx.session, ctx.guilds, ctx.channels, Some(channel_id));
    let max = usize::try_from(limits.max_attachments).unwrap_or(usize::MAX);
    if present.saturating_add(files.len()) > max {
        return Err(Some(UploadRefusal::TooMany {
            max: limits.max_attachments,
        }));
    }
    if files
        .iter()
        .any(|file| file.size > limits.max_attachment_size)
    {
        return Err(Some(UploadRefusal::TooLarge {
            max: limits.max_attachment_size,
        }));
    }
    Ok(())
}

/// A file joining the tray: a name with the `SPOILER_` prefix makes it a spoiler, shown and
/// kept without the prefix (which the send adds back).
fn pending_attachment(file: FileRef) -> PendingAttachment {
    let (filename, spoiler) = match without_spoiler_prefix(&file.name) {
        Some(name) => (name.to_owned(), true),
        None => (file.name.clone(), false),
    };
    PendingAttachment {
        file,
        filename,
        description: None,
        spoiler,
    }
}

fn without_spoiler_prefix(name: &str) -> Option<&str> {
    name.strip_prefix(SPOILER_PREFIX)
        .filter(|rest| !rest.is_empty())
}

fn attachment_mut(
    composers: &mut Composers,
    channel_id: Snowflake,
    index: usize,
) -> Option<&mut PendingAttachment> {
    composers
        .by_channel
        .get_mut(&channel_id)?
        .attachments
        .get_mut(index)
}

/// "Save" in `AttachmentEditModal`: a blank name keeps the old one; alt text only for
/// images and videos, trimmed, blank for none.
fn edit(
    attachment: &mut PendingAttachment,
    filename: &str,
    description: Option<&str>,
    spoiler: bool,
) {
    if !filename.trim().is_empty() {
        let name = without_spoiler_prefix(filename).unwrap_or(filename);
        attachment.filename = name.chars().take(MAX_FILENAME_CHARS).collect();
    }
    let media = attachment.file.content_type.to_ascii_lowercase();
    if media.starts_with("image/") || media.starts_with("video/") {
        attachment.description = description
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(|text| text.chars().take(MAX_DESCRIPTION_CHARS).collect());
    }
    attachment.spoiler = spoiler;
}

/// A cancelled job's draft comes back: its files before any added since, its text, reply
/// and sticker unless new ones were written meanwhile.
/// A voice message's job is over: its encoded file is deleted (the runtime deletes only
/// inside its voice message folder). Nothing for any other job.
fn delete_voice_file(job: UploadJob, effects: &mut Effects<'_>) {
    if let Some(voice) = job.voice {
        effects.push(Effect::VoiceNote(VoiceNoteCommand::DeleteFile(voice.file)));
    }
}

fn restore(composers: &mut Composers, job: UploadJob) {
    restore_draft(composers, job.channel_id, job.draft);
}

fn restore_draft(composers: &mut Composers, channel_id: Snowflake, sent: Draft) {
    let draft = composers.draft(channel_id);
    if draft.text.is_empty() {
        draft.text = sent.text;
        draft.mentions = sent.mentions;
    }
    if draft.reply.is_none() {
        draft.reply = sent.reply;
    }
    if draft.sticker.is_none() {
        draft.sticker = sent.sticker;
    }
    let newer = std::mem::replace(&mut draft.attachments, sent.attachments);
    draft.attachments.extend(newer);
}

/// Undoes [`restore_draft`] for a send that went through after all: its files leave the
/// tray (those added since stay), and its text, reply and sticker go unless they changed
/// since.
fn unrestore_draft(composers: &mut Composers, channel_id: Snowflake, sent: &Draft) {
    let Some(draft) = composers.by_channel.get_mut(&channel_id) else {
        return;
    };
    draft.attachments.retain(|attachment| {
        !sent
            .attachments
            .iter()
            .any(|gone| gone.file.id == attachment.file.id)
    });
    if !sent.text.is_empty() && draft.text == sent.text {
        draft.text.clear();
        draft.cursor = 0;
        draft.mentions.clear();
    }
    if sent.reply.is_some() && draft.reply == sent.reply {
        draft.reply = None;
    }
    if sent.sticker.is_some() && draft.sticker == sent.sticker {
        draft.sticker = None;
    }
}

/// What kind of file a tray tile shows (its icon), as the original's `getFileIcon`
/// (`ChannelAttachmentArea.tsx`); images and videos show a preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileKind {
    Image,
    Video,
    Audio,
    Pdf,
    Text,
    Archive,
    Code,
    Other,
}

impl FileKind {
    /// By media type first, then by extension.
    #[must_use]
    pub fn of(name: &str, content_type: &str) -> Self {
        let media = content_type.to_ascii_lowercase();
        let extension = name
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase())
            .unwrap_or_default();
        let extension = extension.as_str();
        if media.starts_with("image/") {
            Self::Image
        } else if media.starts_with("video/") {
            Self::Video
        } else if media.starts_with("audio/") {
            Self::Audio
        } else if media == "application/pdf" {
            Self::Pdf
        } else if media.starts_with("text/")
            || matches!(extension, "txt" | "md" | "markdown" | "rtf")
        {
            Self::Text
        } else if matches!(
            media.as_str(),
            "application/zip"
                | "application/x-zip-compressed"
                | "application/x-rar-compressed"
                | "application/x-7z-compressed"
        ) || matches!(extension, "zip" | "rar" | "7z" | "tar" | "gz")
        {
            Self::Archive
        } else if media.starts_with("application/") && CODE_EXTENSIONS.contains(&extension) {
            Self::Code
        } else {
            Self::Other
        }
    }
}

/// The extensions `getFileIcon` shows as code.
const CODE_EXTENSIONS: [&str; 18] = [
    "js", "ts", "jsx", "tsx", "html", "css", "json", "xml", "py", "java", "cpp", "c", "cs", "php",
    "rb", "go", "rs", "swift",
];

/// One tile of the upload tray.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayItem {
    /// The name it is sent with, without the `SPOILER_` prefix.
    pub name: String,
    /// In bytes.
    pub size: u64,
    pub kind: FileKind,
    pub spoiler: bool,
    /// Alt text.
    pub description: Option<String>,
}

/// The upload tray of `channel_id`'s composer, in send order.
#[must_use]
pub fn upload_tray(app: &App, channel_id: Snowflake) -> Vec<TrayItem> {
    app.chat
        .composer
        .by_channel
        .get(&channel_id)
        .map(|draft| {
            draft
                .attachments
                .iter()
                .map(|attachment| TrayItem {
                    name: attachment.filename.clone(),
                    size: attachment.file.size,
                    kind: FileKind::of(&attachment.file.name, &attachment.file.content_type),
                    spoiler: attachment.spoiler,
                    description: attachment.description.clone(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// How far the upload job of the pending message sent with `nonce` is, from 0 to 1: the
/// progress row of that message. `None` when there is no such job or it failed.
#[must_use]
pub fn upload_progress(app: &App, nonce: &str) -> Option<f32> {
    let job = app.chat.uploads.jobs.get(nonce)?;
    if job.state != UploadState::Uploading {
        return None;
    }
    if job.total == 0 {
        return Some(0.0);
    }
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "a fraction for a progress bar"
    )]
    let fraction = (job.sent as f64 / job.total as f64) as f32;
    Some(fraction.clamp(0.0, 1.0))
}
