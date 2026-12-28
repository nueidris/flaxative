//! The composer of each channel (Text chat spec §3.2, §6.2 "Send", "Edit", "Typing"): the
//! draft with its mention spans and cursor, the reply, the attachments waiting to be sent, a
//! pending sticker and the inline edit; sends, edits, the `@everyone` confirm, slowmode,
//! typing announcements and the drafts' persistence.
//!
//! A send is prepared here and handed to [`Messages`](crate::Messages) through the outbox
//! ([`Composers::take_outbox`], drained by [`App::apply`](crate::App::apply)), which shows it
//! at once as pending and emits [`ApiRequest::SendRichMessage`]. The Foundation path stays
//! for the UI that still uses it: `DraftChanged` writes `ui.drafts`, and a `SendDraft` with
//! text there is sent by `Messages` as before (`ChatCtx::legacy_send`); the composer then
//! does nothing with it.
//!
//! A send with files becomes an upload job instead ([`Composers::send_with_files`], Text
//! chat 12): the same checks, then a pending message and a job that [`Uploads`](super::Uploads)
//! takes over in the same event and starts ([`UploadCommand::Start`](super::UploadCommand)).

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use fluxer_proto::models::{
    AllowedMentions, AttachmentPayload, AttachmentPayloadId, GuildMember, MentionReplyFlags,
    MessageReference, MessageReferenceRequest, PollCreate, SendMessageRequest, StickerItem,
};
use fluxer_proto::{
    AttachmentFlags, Channel, GatewayEvent, Message, MessageFlags, MessageType, Permissions,
    Snowflake,
};

use super::actions::{ActionBlock, Confirm};
use super::auth_tokens::{self, Held};
use super::autocomplete::{self, AutocompleteItem, AutocompleteState, Sources, Trigger};
use super::content::{ConvertRules, wire_with};
use super::expressions::Expressions;
use super::port::{AutocompleteAction, EmojiRef, FileRef, PickTarget, UploadJobSpec, UploadPath};
use super::settings::ChatSettings;
use super::state::resolve_limits;
use super::threads::Threads;
use super::uploads::{SPOILER_PREFIX, UploadJob, UploadState};
use super::voice_note::VoiceNoteFile;
use super::{ChatCtx, Effects, polls, thread_admin};
use crate::effect::ApiRequest;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::TimerId;
use crate::messages::{MessageState, PendingPreview};
use crate::typing::{RollingTyping, TypingDecision, composer_typing};

/// Drafts are written to local storage this long after the last edit (spec §3.2).
pub const DRAFT_SAVE_DELAY: Duration = Duration::from_millis(400);

/// `@everyone`, `@here` and role mentions reaching more members than this ask first
/// (`MENTION_EVERYONE_THRESHOLD`, `fork:fluxer_app/src/features/messaging/hooks/useTextareaSubmit.ts`).
pub const MENTION_CONFIRM_THRESHOLD: u64 = 50;

/// The slowmode countdown's step.
const SLOWMODE_TICK: Duration = Duration::from_secs(1);

/// Every channel's composer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Composers {
    /// The draft of each channel (and thread) that has one.
    pub by_channel: HashMap<Snowflake, Draft>,
    /// The autocomplete popup of the focused composer, if it is open.
    pub autocomplete: Option<AutocompleteState>,
    /// Upload jobs started during the current event, until the uploads reducer takes them
    /// (later in the same event); empty between events.
    pub(crate) started: Vec<StartedUpload>,
    /// Whole seconds left of each channel's slowmode cooldown; channels without one are
    /// absent.
    pub slowmode: HashMap<Snowflake, u32>,
    slowmode_tick: Option<TimerId>,
    typing: RollingTyping,
    /// Fires [`DRAFT_SAVE_DELAY`] after the last draft change.
    draft_save: Option<TimerId>,
    /// The drafts are to be written (the save timer fired).
    drafts_due: bool,
    /// Sends prepared by this event, for `Messages`.
    outbox: Vec<(Snowflake, SendMessageRequest, PendingPreview)>,
    /// The text each channel just sent and the cursor it was sent with, until its composer
    /// shows something else: a `ComposerEdited` with that text and another cursor is a
    /// stale echo and changes nothing (#400, Daily use 22b).
    sent_echo: HashMap<Snowflake, (String, usize)>,
    /// The send [`Confirm::Everyone`] asks about, as it was then.
    mention_asked: Option<Held>,
}

/// What the user already agreed to for one [`Composers::send`], in the order it is asked.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Accepted {
    Nothing,
    Token,
    /// The `@everyone` confirm, which comes after the token's.
    Everyone,
}

/// What is being written in one channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    /// The channel (or thread) it is written in.
    pub channel_id: Snowflake,
    /// The text as typed, with mentions shown by name.
    pub text: String,
    /// The cursor, a byte offset into `text`.
    pub cursor: usize,
    /// What the mention-like spans of `text` stand for, in text order.
    pub mentions: Vec<MentionSpan>,
    pub reply: Option<ReplyTo>,
    /// Files waiting to be sent, in tray order (the send order).
    pub attachments: Vec<PendingAttachment>,
    /// A sticker held while the composer has text (sent with it).
    pub sticker: Option<StickerRef>,
    /// The message being edited inline, if any.
    pub edit: Option<EditState>,
}

/// A span of the draft's text that stands for something else on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionSpan {
    /// Byte range in [`Draft::text`].
    pub start: usize,
    pub end: usize,
    pub kind: MentionKind,
}

/// What a [`MentionSpan`] stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MentionKind {
    /// `<@id>`.
    User(Snowflake),
    /// `<@&id>`.
    Role(Snowflake),
    /// `<#id>`.
    Channel(Snowflake),
    /// `@everyone`.
    Everyone,
    /// `@here`.
    Here,
    /// `<:name:id>`, `<a:name:id>` or the Unicode characters.
    Emoji(EmojiRef),
}

/// The message the draft replies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplyTo {
    pub message_id: Snowflake,
    /// Whether the target is an eligible guild message whose author can be mentioned.
    pub can_mention: bool,
    /// "@ On": the author is pinged (`allowed_mentions.replied_user`).
    pub mention: bool,
}

impl ReplyTo {
    /// The send's `message_reference`, for a reply in `channel_id`.
    fn reference(self, channel_id: Snowflake) -> MessageReferenceRequest {
        MessageReferenceRequest {
            message_id: self.message_id,
            channel_id,
            guild_id: None,
            r#type: 0,
            attachment_ids: Vec::new(),
            embed_indices: Vec::new(),
        }
    }

    /// A full message can later reveal its webhook identity. Revalidate the known
    /// target before handing a request off, without treating missing history as a
    /// new fact. Once this reply is ineligible, never turn its eligibility back on.
    pub(crate) fn recheck_known_target(&mut self, ctx: &ChatCtx<'_>, channel_id: Snowflake) {
        let known_dm = ctx.channels.by_id.get(&channel_id)
            .is_some_and(|channel| channel.guild_id.is_none());
        let known_ineligible_author = ctx.messages.by_channel.get(&channel_id)
            .and_then(|messages| messages.items.get(&self.message_id))
            .filter(|record| record.state == MessageState::Sent)
            .is_some_and(|record| !reply_author_can_mention(&record.message, ctx.me.id));
        if !self.can_mention || known_dm || known_ineligible_author {
            self.can_mention = false;
            self.mention = false;
        }
    }

    /// The send's `allowed_mentions`, following the "@ On" toggle.
    pub(crate) fn allowed_mentions(self) -> AllowedMentions {
        AllowedMentions {
            replied_user: self.can_mention && self.mention,
            ..AllowedMentions::default()
        }
    }
}

/// A file in the upload tray.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAttachment {
    pub file: FileRef,
    /// The name it is sent with (without the `SPOILER_` prefix, which is added on send).
    pub filename: String,
    /// Alt text.
    pub description: Option<String>,
    pub spoiler: bool,
}

/// A sticker waiting to be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickerRef {
    pub id: Snowflake,
    pub name: String,
    pub animated: bool,
}

/// An inline edit in progress. While it is open, `ComposerEdited` for the channel edits its
/// text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditState {
    /// A correction already contains wire text. Keep it literal across token confirmation.
    pub(crate) literal: bool,
    pub message_id: Snowflake,
    /// The edited text.
    pub text: String,
    pub mentions: Vec<MentionSpan>,
    /// The cursor, a byte offset into `text`.
    pub cursor: usize,
}

impl Draft {
    /// Only a plain chat draft can be submitted as a correction.
    #[must_use]
    pub fn is_correction(&self) -> bool {
        self.correction().is_some()
    }

    fn correction(&self) -> Option<SedCommand> {
        if self.edit.is_some()
            || self.reply.is_some()
            || self.sticker.is_some()
            || !self.attachments.is_empty()
        {
            return None;
        }
        parse_sed_command(&self.text)
    }

    pub(crate) fn new(channel_id: Snowflake) -> Self {
        Self {
            channel_id,
            ..Self::default()
        }
    }

    /// The draft with its cursors at the start, to compare what would be sent.
    pub(crate) fn without_cursors(&self) -> Self {
        let mut draft = self.clone();
        draft.cursor = 0;
        if let Some(edit) = &mut draft.edit {
            edit.cursor = 0;
        }
        draft
    }

    /// The text being typed: the inline edit's while editing, else the draft's.
    fn active(&mut self) -> (&mut String, &mut Vec<MentionSpan>, &mut usize) {
        match &mut self.edit {
            Some(edit) => (&mut edit.text, &mut edit.mentions, &mut edit.cursor),
            None => (&mut self.text, &mut self.mentions, &mut self.cursor),
        }
    }
}

/// The text of a `/tts` command (`CommandUtils.ts:150-156`): the draft trimmed, `/tts `
/// then text that is not blank, trimmed; `None` for anything else.
#[must_use]
pub fn parse_tts(draft: &str) -> Option<&str> {
    let rest = draft.trim().strip_prefix("/tts")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    (!rest.is_empty()).then_some(rest)
}

/// A literal quick correction (`s/search/replacement/` or its `g` form). The fields are
/// parsed with escaped `/` and `\\`; replacement metacharacters stay literal.
#[derive(Debug, PartialEq, Eq)]
struct SedCommand {
    search: String,
    replacement: String,
    global: bool,
}

pub(crate) fn is_replace_command(text: &str) -> bool {
    parse_sed_command(text).is_some()
}

fn parse_sed_command(draft: &str) -> Option<SedCommand> {
    let body = draft
        // ECMAScript trimStart includes BOM but not the NEL character U+0085.
        .trim_start_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
        .strip_prefix("s/")?
        .trim_end_matches(['\r', '\n']);
    // Internal line breaks are literal, as in the canonical segment parser.
    let mut chars = body.chars().peekable();
    let mut search = String::new();
    let mut replacement = String::new();
    let mut in_replacement = false;
    while let Some(ch) = chars.next() {
        let field = if in_replacement {
            &mut replacement
        } else {
            &mut search
        };
        match ch {
            '/' if in_replacement => {
                let global = match (chars.next(), chars.next()) {
                    (None, _) => false,
                    (Some('g'), None) => true,
                    _ => return None,
                };
                return Some(SedCommand {
                    search,
                    replacement,
                    global,
                });
            }
            '/' if !field.is_empty() => in_replacement = true,
            '/' => return None,
            '\\' if matches!(chars.peek().copied(), Some('/' | '\\')) => field.push(chars.next()?),
            other => field.push(other),
        }
    }
    in_replacement.then_some(SedCommand {
        search,
        replacement,
        global: false,
    })
}

impl SedCommand {
    /// Check expansion before allocating the global substitution.
    fn fits(&self, content: &str, limit: usize) -> bool {
        let count = content
            .matches(&self.search)
            .take(if self.global { usize::MAX } else { 1 })
            .count();
        if count == 0 {
            return true;
        }
        let remaining =
            super::content::utf16_len(content) - count * super::content::utf16_len(&self.search);
        remaining.saturating_add(count.saturating_mul(super::content::utf16_len(&self.replacement)))
            <= limit
    }
}

fn apply_sed_command(content: &str, command: &SedCommand) -> String {
    if command.global {
        content.replace(&command.search, &command.replacement)
    } else {
        content.replacen(&command.search, &command.replacement, 1)
    }
}

/// What the composer's reducer reads besides its own state.
pub(crate) struct ComposerEnv<'a> {
    pub ctx: &'a ChatCtx<'a>,
    pub expressions: &'a Expressions,
    pub settings: &'a ChatSettings,
    pub threads: &'a Threads,
}

impl ComposerEnv<'_> {
    fn sources(&self) -> Sources<'_> {
        Sources {
            ctx: self.ctx,
            expressions: self.expressions,
            settings: self.settings,
        }
    }

    pub(crate) fn rules(&self, channel_id: Snowflake) -> ConvertRules {
        ConvertRules {
            custom_emoji: autocomplete::usable_custom_emoji(self.ctx, self.expressions, channel_id)
                .1,
            convert_emoticons: self.settings.convert_emoticons,
        }
    }

    fn permissions(&self, channel: &Channel) -> Permissions {
        self.ctx.guilds.permissions_in(self.ctx.me.id, channel)
    }

    /// Why the user's messages in `channel_id` cannot be edited now, if so.
    fn edit_block(&self, channel_id: Snowflake) -> Option<&'static str> {
        thread_admin::edit_block(
            self.threads,
            self.ctx.channels,
            self.ctx.guilds,
            self.ctx.me.id,
            channel_id,
        )
        .and_then(ActionBlock::text)
    }
}

impl Composers {
    /// `toast` gets the reason when the thread's state refuses an edit.
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        env: &ComposerEnv<'_>,
        confirm: &mut Option<Confirm>,
        toast: &mut Option<String>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => self.on_user(action, env, confirm, toast, effects),
            CoreEvent::Timer(timer) => self.on_timer(*timer, effects),
            CoreEvent::Api(ApiResult::TypingCooldown {
                channel_id,
                message_send_cooldown_ms,
            }) => {
                let seconds = message_send_cooldown_ms.div_ceil(1000);
                self.set_slowmode(
                    *channel_id,
                    u32::try_from(seconds).unwrap_or(u32::MAX),
                    effects,
                );
            }
            CoreEvent::Gateway(GatewayEvent::ChannelDelete(channel)) => {
                if self.by_channel.remove(&channel.id).is_some() {
                    self.schedule_save(effects);
                }
                self.slowmode.remove(&channel.id);
                self.sent_echo.remove(&channel.id);
            }
            CoreEvent::Gateway(GatewayEvent::MessageDelete { id, channel_id, .. }) => {
                if let Some(draft) = self.by_channel.get_mut(channel_id) {
                    if draft
                        .edit
                        .as_ref()
                        .is_some_and(|edit| edit.message_id == *id)
                    {
                        draft.edit = None;
                    }
                    if draft.reply.is_some_and(|reply| reply.message_id == *id) {
                        draft.reply = None;
                    }
                }
            }
            _ => {}
        }
        // The reply mention warning goes with the reply it is about.
        if let Some(Confirm::ReplyMention {
            channel_id,
            message_id,
            ..
        }) = *confirm
            && self.reply_to(channel_id, message_id).is_none()
        {
            *confirm = None;
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one arm per composer action, each short"
    )]
    fn on_user(
        &mut self,
        action: &UserAction,
        env: &ComposerEnv<'_>,
        confirm: &mut Option<Confirm>,
        toast: &mut Option<String>,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::ComposerEdited {
                channel_id,
                text,
                cursor,
            } => {
                // The new-post composer of a forum or media channel announces no typing
                // (`typingEnabled={false}`, Text chat 39), nor does a disabled one
                // (`enabled: !disabled`, `LexicalChannelTextareaContent.tsx:976`).
                let typing = env
                    .ctx
                    .channels
                    .by_id
                    .get(channel_id)
                    .is_none_or(|channel| {
                        super::channel_kinds::has_messages(channel)
                            && (channel.guild_id.is_none()
                                || env
                                    .permissions(channel)
                                    .contains(Permissions::SEND_MESSAGES))
                    });
                self.on_edited(*channel_id, text, *cursor, typing, effects);
            }
            UserAction::DraftEdited {
                channel_id,
                text,
                cursor,
            } => {
                let editing = self
                    .by_channel
                    .get(channel_id)
                    .is_some_and(|draft| draft.edit.is_some());
                if editing {
                    // The text under the edit box, kept for when the edit is over (#400).
                    let draft = self.draft(*channel_id);
                    let changed = draft.text != *text;
                    if changed {
                        adjust_spans(&mut draft.mentions, &draft.text, text);
                        text.clone_into(&mut draft.text);
                    }
                    draft.cursor = clamp_boundary(text, *cursor);
                    if changed {
                        self.schedule_save(effects);
                    }
                } else {
                    self.on_edited(*channel_id, text, *cursor, false, effects);
                }
            }
            // Another composer is built from the store: nothing it says is an echo.
            UserAction::SelectChannel(_) => {
                self.sent_echo.clear();
                self.drop_mention_confirm(confirm);
            }
            UserAction::SelectGuild(_) => self.drop_mention_confirm(confirm),
            UserAction::SendDraft(channel_id) if !env.ctx.legacy_send => {
                if let Some(command) = self.by_channel.get(channel_id).and_then(Draft::correction) {
                    if !env.ctx.channels.by_id.contains_key(channel_id) {
                        return;
                    }
                    self.finish_text_send(*channel_id, effects);
                    let Some((message_id, content)) = latest_editable(env.ctx, *channel_id) else {
                        return;
                    };
                    if let Some(reason) = env.edit_block(*channel_id) {
                        *toast = Some(reason.to_owned());
                        return;
                    }
                    let limit = resolve_limits(
                        env.ctx.session,
                        env.ctx.guilds,
                        env.ctx.channels,
                        Some(*channel_id),
                    )
                    .max_message_length as usize;
                    if !command.fits(content, limit) {
                        *toast = Some("Message is too long".to_owned());
                        return;
                    }
                    let text = apply_sed_command(content, &command);
                    if text != content {
                        self.draft(*channel_id).edit = Some(EditState {
                            message_id,
                            cursor: text.len(),
                            literal: true,
                            text,
                            mentions: Vec::new(),
                        });
                        self.save_edit(*channel_id, false, env, confirm, toast, effects);
                    }
                } else {
                    self.send(*channel_id, Accepted::Nothing, env, confirm, effects);
                }
            }
            // The Foundation path sends the text of `ui.drafts`; files in the tray still go
            // as their own upload job.
            UserAction::SendDraft(channel_id) => {
                self.send_with_files(*channel_id, &env.rules(*channel_id), env.ctx, effects);
            }
            UserAction::SendPoll { channel_id, poll } => {
                self.send_poll(*channel_id, poll, env.ctx, effects);
            }
            UserAction::ConfirmEveryone(send) => {
                if matches!(confirm, Some(Confirm::Everyone { .. })) {
                    *confirm = None;
                    if let Some(Held::Send(draft)) = self.mention_asked.take()
                        && *send
                        && self.is_unchanged(&draft)
                    {
                        let accepted = Accepted::Everyone;
                        self.send(draft.channel_id, accepted, env, confirm, effects);
                    }
                }
            }
            UserAction::ConfirmAuthToken => {
                match confirm.as_ref().and_then(Confirm::held).cloned() {
                    Some(Held::Send(draft)) => {
                        *confirm = None;
                        if self.is_unchanged(&draft) {
                            self.send(draft.channel_id, Accepted::Token, env, confirm, effects);
                        }
                    }
                    Some(Held::Edit(draft)) => {
                        *confirm = None;
                        if self.is_unchanged(&draft) {
                            self.save_edit(draft.channel_id, true, env, confirm, toast, effects);
                        }
                    }
                    Some(Held::ForumPost { .. } | Held::Forward { .. }) | None => {}
                }
            }
            UserAction::StartReply {
                channel_id,
                message_id,
                mention,
            } => {
                let channel_id = *channel_id;
                let Some(channel) = env.ctx.channels.by_id.get(&channel_id) else {
                    return;
                };
                let Some(record) = env
                    .ctx
                    .messages
                    .by_channel
                    .get(&channel_id)
                    .and_then(|messages| messages.items.get(message_id))
                    .filter(|record| record.state == MessageState::Sent)
                else {
                    return;
                };
                // On by default only when the target is a mentionable guild message. Bot
                // messages remain eligible; webhook-authored messages do not.
                let can_mention = channel.guild_id.is_some()
                    && reply_author_can_mention(&record.message, env.ctx.me.id);
                let default = can_mention
                    && reply_preference(env.ctx, channel_id, *message_id)
                        .default_mention()
                        .unwrap_or(true);
                self.draft(channel_id).reply = Some(ReplyTo {
                    message_id: *message_id,
                    can_mention,
                    mention: default,
                });
                if default && !*mention {
                    self.toggle_mention(channel_id, env.ctx, confirm);
                }
            }
            UserAction::ToggleReplyMention(channel_id) => {
                self.toggle_mention(*channel_id, env.ctx, confirm);
            }
            UserAction::ConfirmReplyMention => {
                if let Some(Confirm::ReplyMention {
                    channel_id,
                    message_id,
                    mention,
                }) = *confirm
                {
                    *confirm = None;
                    let available = reply_can_mention(env.ctx, channel_id, message_id);
                    if let Some(reply) = self.reply_to(channel_id, message_id) {
                        if available && reply.can_mention {
                            reply.mention = mention;
                        } else {
                            reply.can_mention = false;
                            reply.mention = false;
                        }
                    }
                }
            }
            UserAction::CancelReply(channel_id) => {
                if let Some(draft) = self.by_channel.get_mut(channel_id) {
                    draft.reply = None;
                }
            }
            UserAction::StartEdit {
                channel_id,
                message_id,
            } => {
                let channel_id = *channel_id;
                if editable(env.ctx, channel_id, *message_id).is_some() {
                    match env.edit_block(channel_id) {
                        Some(reason) => *toast = Some(reason.to_owned()),
                        None => self.start_edit(channel_id, *message_id, env),
                    }
                }
            }
            UserAction::EditLastMessage(channel_id) => {
                let channel_id = *channel_id;
                if self
                    .by_channel
                    .get(&channel_id)
                    .is_some_and(|draft| !draft.text.is_empty() || draft.edit.is_some())
                    // Without a toast, as in the original (`handleArrowUpEmpty`).
                    || env.edit_block(channel_id).is_some()
                {
                    return;
                }
                if let Some((message_id, _)) = latest_editable(env.ctx, channel_id) {
                    self.start_edit(channel_id, message_id, env);
                }
            }
            UserAction::SaveEdit(channel_id) => {
                self.save_edit(*channel_id, false, env, confirm, toast, effects);
            }
            UserAction::CancelEdit(channel_id) => {
                if let Some(draft) = self.by_channel.get_mut(channel_id) {
                    draft.edit = None;
                }
                self.close_autocomplete(Some(*channel_id));
            }
            UserAction::ComposerEscape(channel_id) => self.escape(*channel_id),
            UserAction::ComposerAutocomplete(action) => self.on_autocomplete(*action, env, effects),
            UserAction::PickEmoji {
                target: PickTarget::Composer { channel_id },
                emoji,
                ..
            } => {
                let channel_id = *channel_id;
                let (insert, kind) = match emoji {
                    EmojiRef::Unicode(surrogates) => (surrogates.clone(), None),
                    EmojiRef::Custom { name, .. } => {
                        (format!(":{name}:"), Some(MentionKind::Emoji(emoji.clone())))
                    }
                };
                let draft = self.draft(channel_id);
                let editing = draft.edit.is_some();
                let (text, mentions, cursor) = draft.active();
                let at = clamp_boundary(text, *cursor);
                replace(text, mentions, at..at, &insert, kind);
                *cursor = at + insert.len();
                if !editing {
                    self.schedule_save(effects);
                }
            }
            // "Mention" (Daily use 18, `useTextareaExpressionHandlers.ts:121-150`): `@tag`
            // as a pill at the end of the text, after a space unless the text is empty or
            // ends with one; the cursor goes after it.
            UserAction::MentionUser {
                user_id,
                channel_id,
            } => {
                // The composer the action names, else the selected channel's.
                let Some(channel_id) = channel_id.or(env.ctx.ui.selected_channel) else {
                    return;
                };
                let Some(user) = env.ctx.users.get(*user_id) else {
                    return;
                };
                let tag = format!(
                    "@{}",
                    crate::selectors::profile::user_tag(user, env.ctx.session.unique_usernames)
                );
                let draft = self.draft(channel_id);
                let editing = draft.edit.is_some();
                let (text, mentions, cursor) = draft.active();
                let end = text.len();
                let space = !text.is_empty() && !text.ends_with(' ');
                let insert = if space { format!(" {tag}") } else { tag };
                let start = if space { end + 1 } else { end };
                replace(text, mentions, end..end, &insert, None);
                let at = mentions
                    .iter()
                    .position(|span| span.start > start)
                    .unwrap_or(mentions.len());
                mentions.insert(
                    at,
                    MentionSpan {
                        start,
                        end: text.len(),
                        kind: MentionKind::User(*user_id),
                    },
                );
                *cursor = text.len();
                if !editing {
                    self.schedule_save(effects);
                }
            }
            _ => {}
        }
    }

    /// The reply being written in `channel_id`, if it is to this message.
    fn reply_to(&mut self, channel_id: Snowflake, message_id: Snowflake) -> Option<&mut ReplyTo> {
        self.by_channel
            .get_mut(&channel_id)?
            .reply
            .as_mut()
            .filter(|reply| reply.message_id == message_id)
    }

    /// Turns the reply's mention over, or asks first when its author wants the sender warned.
    fn toggle_mention(
        &mut self,
        channel_id: Snowflake,
        ctx: &ChatCtx<'_>,
        confirm: &mut Option<Confirm>,
    ) {
        let Some(message_id) = self
            .by_channel
            .get(&channel_id)
            .and_then(|draft| draft.reply.as_ref())
            .map(|reply| reply.message_id)
        else {
            return;
        };
        let available = reply_can_mention(ctx, channel_id, message_id);
        let Some(reply) = self
            .by_channel
            .get_mut(&channel_id)
            .and_then(|draft| draft.reply.as_mut())
        else {
            return;
        };
        if !available || !reply.can_mention {
            reply.can_mention = false;
            reply.mention = false;
            if matches!(
                *confirm,
                Some(Confirm::ReplyMention { channel_id: pending, .. }) if pending == channel_id
            ) {
                *confirm = None;
            }
            return;
        }
        let mention = !reply.mention;
        if reply_preference(ctx, channel_id, message_id).warns_against(mention) {
            *confirm = Some(Confirm::ReplyMention {
                channel_id,
                message_id,
                mention,
            });
        } else {
            reply.mention = mention;
        }
    }

    /// The draft of `channel_id`, created empty if need be.
    pub(crate) fn draft(&mut self, channel_id: Snowflake) -> &mut Draft {
        self.by_channel
            .entry(channel_id)
            .or_insert_with(|| Draft::new(channel_id))
    }

    fn on_edited(
        &mut self,
        channel_id: Snowflake,
        text: &str,
        cursor: usize,
        typing: bool,
        effects: &mut Effects<'_>,
    ) {
        let editing = self
            .by_channel
            .get(&channel_id)
            .is_some_and(|draft| draft.edit.is_some());
        if !editing {
            // The composer still showing the text just sent tells of a cursor move: a stale
            // echo (#400). The same text with the cursor it was sent with cannot be one (the
            // composer tells only changes): it was typed or pasted again.
            if self
                .sent_echo
                .get(&channel_id)
                .is_some_and(|(sent, at)| sent == text && *at != cursor)
            {
                return;
            }
            self.sent_echo.remove(&channel_id);
        }
        let draft = self.draft(channel_id);
        let (current, mentions, current_cursor) = draft.active();
        let decision = composer_typing(Some(current), text, editing, typing);
        let changed = current != text;
        if changed {
            adjust_spans(mentions, current, text);
            text.clone_into(current);
        }
        *current_cursor = clamp_boundary(text, cursor);
        if changed && let Some(edit) = &mut draft.edit {
            edit.literal = false;
        }

        if changed && !editing {
            match decision {
                TypingDecision::Start => self.typing.start(channel_id, effects),
                TypingDecision::Stop => self.typing.stop(channel_id),
                TypingDecision::None => {}
            }
            self.schedule_save(effects);
        }
        self.track_trigger(channel_id, text, cursor);
    }

    /// Opens, keeps or closes the popup for the trigger before the cursor.
    fn track_trigger(&mut self, channel_id: Snowflake, text: &str, cursor: usize) {
        match autocomplete::detect(text, cursor) {
            None => self.close_autocomplete(Some(channel_id)),
            Some((trigger, _)) => {
                let same = self.autocomplete.as_ref().is_some_and(|state| {
                    state.channel_id == Some(channel_id) && state.trigger.as_ref() == Some(&trigger)
                });
                if !same {
                    self.autocomplete = Some(AutocompleteState {
                        channel_id: Some(channel_id),
                        selected: 0,
                        dismissed: false,
                        trigger: Some(trigger),
                    });
                }
            }
        }
    }

    fn close_autocomplete(&mut self, channel_id: Option<Snowflake>) {
        if self
            .autocomplete
            .as_ref()
            .is_some_and(|state| state.channel_id == channel_id)
        {
            self.autocomplete = None;
        }
    }

    fn on_autocomplete(
        &mut self,
        action: AutocompleteAction,
        env: &ComposerEnv<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(state) = self.autocomplete.clone() else {
            return;
        };
        let (Some(channel_id), Some(trigger)) = (state.channel_id, state.trigger.clone()) else {
            return;
        };
        if action == AutocompleteAction::Dismiss {
            if let Some(state) = &mut self.autocomplete {
                state.dismissed = true;
            }
            return;
        }
        if state.dismissed {
            return;
        }
        let sections = autocomplete::build(&env.sources(), channel_id, &trigger);
        let count: usize = sections.iter().map(|section| section.items.len()).sum();
        if count == 0 {
            return;
        }
        let current = state.selected.min(count - 1);
        match action {
            AutocompleteAction::Up => {
                if let Some(state) = &mut self.autocomplete {
                    state.selected = (current + count - 1) % count;
                }
            }
            AutocompleteAction::Down => {
                if let Some(state) = &mut self.autocomplete {
                    state.selected = (current + 1) % count;
                }
            }
            AutocompleteAction::Select(index) => {
                if let Some(item) = autocomplete::nth(&sections, index).cloned() {
                    self.pick(channel_id, &item, &trigger, effects);
                }
            }
            AutocompleteAction::Dismiss => {}
        }
    }

    /// Applies a pick: the trigger text is replaced (stickers and saved media are sent
    /// instead), and the popup closes.
    fn pick(
        &mut self,
        channel_id: Snowflake,
        item: &AutocompleteItem,
        trigger: &Trigger,
        effects: &mut Effects<'_>,
    ) {
        self.autocomplete = None;
        let draft = self.draft(channel_id);
        let editing = draft.edit.is_some();
        let (text, mentions, cursor) = draft.active();
        let Some((_, range)) = autocomplete::detect(text, *cursor) else {
            return;
        };
        match item {
            AutocompleteItem::Sticker { id, name, animated } => {
                replace(text, mentions, range.clone(), "", None);
                *cursor = range.start;
                if !editing {
                    draft.sticker = Some(StickerRef {
                        id: *id,
                        name: name.clone(),
                        animated: *animated,
                    });
                }
            }
            AutocompleteItem::Meme { id, .. } => {
                replace(text, mentions, range.clone(), "", None);
                *cursor = range.start;
                if !editing {
                    self.outbox.push((
                        channel_id,
                        SendMessageRequest {
                            favorite_meme_id: Some(*id),
                            ..SendMessageRequest::default()
                        },
                        PendingPreview::default(),
                    ));
                }
            }
            _ => {
                let (insert, kind) = autocomplete::insertion(item, trigger);
                let insert = if matches!(trigger, Trigger::React(_)) {
                    insert
                } else {
                    format!("{insert} ")
                };
                let start = range.start;
                replace(text, mentions, range, &insert, None);
                if let Some(kind) = kind {
                    // The trailing space is not part of the pill.
                    let end = start + insert.trim_end().len();
                    let at = mentions
                        .iter()
                        .position(|span| span.start > start)
                        .unwrap_or(mentions.len());
                    mentions.insert(at, MentionSpan { start, end, kind });
                }
                *cursor = start + insert.len();
            }
        }
        if !editing {
            self.schedule_save(effects);
        }
    }

    fn start_edit(&mut self, channel_id: Snowflake, message_id: Snowflake, env: &ComposerEnv<'_>) {
        let Some(content) = editable(env.ctx, channel_id, message_id) else {
            return;
        };
        let content = content.to_owned();
        self.close_autocomplete(Some(channel_id));
        self.draft(channel_id).edit = Some(EditState {
            literal: false,
            message_id,
            cursor: content.len(),
            text: content,
            mentions: Vec::new(),
        });
    }

    /// Whether the draft is still what the user was asked about: an answer about another one
    /// sends nothing.
    pub(crate) fn is_unchanged(&self, asked: &Draft) -> bool {
        self.by_channel
            .get(&asked.channel_id)
            .is_some_and(|draft| draft.without_cursors() == *asked)
    }

    /// The `@everyone` confirm does not follow the user to another channel.
    fn drop_mention_confirm(&mut self, confirm: &mut Option<Confirm>) {
        self.mention_asked = None;
        if matches!(confirm, Some(Confirm::Everyone { .. })) {
            *confirm = None;
        }
    }

    /// `token_accepted`: the user agreed to send this very edit despite its token. An edit the
    /// thread's state refuses stays open with its text.
    fn save_edit(
        &mut self,
        channel_id: Snowflake,
        token_accepted: bool,
        env: &ComposerEnv<'_>,
        confirm: &mut Option<Confirm>,
        toast: &mut Option<String>,
        effects: &mut Effects<'_>,
    ) {
        let rules = env.rules(channel_id);
        let limit = resolve_limits(
            env.ctx.session,
            env.ctx.guilds,
            env.ctx.channels,
            Some(channel_id),
        )
        .max_message_length;
        let Some(draft) = self.by_channel.get_mut(&channel_id) else {
            return;
        };
        let Some(edit) = draft.edit.clone() else {
            return;
        };
        let Some(record) = env
            .ctx
            .messages
            .by_channel
            .get(&channel_id)
            .and_then(|messages| messages.items.get(&edit.message_id))
        else {
            draft.edit = None;
            return;
        };
        let wire = wire_with(draft, &rules);
        let empty = wire.content.is_empty();
        let keep =
            !record.message.attachments.is_empty() && env.settings.keep_attachments_on_empty_edit;
        if empty && !keep {
            // The edit stays open behind the confirm.
            *confirm = Some(Confirm::Delete {
                channel_id,
                message_id: edit.message_id,
            });
            return;
        }
        if !empty && wire.content == record.message.content {
            draft.edit = None;
            return;
        }
        if wire.length_utf16 > limit as usize {
            return;
        }
        if let Some(reason) = env.edit_block(channel_id) {
            *toast = Some(reason.to_owned());
            return;
        }
        if !token_accepted
            && let Some(warning) =
                auth_tokens::warning(env.ctx.channels, &[channel_id], &wire.content, || {
                    Held::Edit(draft.without_cursors())
                })
        {
            *confirm = Some(warning);
            return;
        }
        effects.api(ApiRequest::PatchMessage {
            channel_id,
            message_id: edit.message_id,
            request: fluxer_proto::models::EditMessageRequest {
                content: Some(wire.content),
                ..Default::default()
            },
        });
        draft.edit = None;
        self.close_autocomplete(Some(channel_id));
    }

    /// Clear submitted text and ignore the editor's stale cursor echo, also for a no-op correction.
    fn finish_text_send(&mut self, channel_id: Snowflake, effects: &mut Effects<'_>) {
        let draft = self.draft(channel_id);
        let sent = (std::mem::take(&mut draft.text), draft.cursor);
        draft.mentions.clear();
        draft.cursor = 0;
        draft.reply = None;
        draft.sticker = None;
        if !sent.0.trim().is_empty() {
            self.sent_echo.insert(channel_id, sent);
        }
        self.typing.sent();
        self.close_autocomplete(Some(channel_id));
        self.schedule_save(effects);
    }

    /// Escape in the composer: the inline edit, then the pending sticker, then the
    /// attachments, then the reply (spec §3.2).
    fn escape(&mut self, channel_id: Snowflake) {
        let Some(draft) = self.by_channel.get_mut(&channel_id) else {
            return;
        };
        if draft.edit.is_some() {
            draft.edit = None;
        } else if draft.sticker.is_some() {
            draft.sticker = None;
        } else if !draft.attachments.is_empty() {
            draft.attachments.clear();
        } else {
            draft.reply = None;
        }
        self.close_autocomplete(Some(channel_id));
    }

    #[allow(
        clippy::too_many_lines,
        reason = "the send's checks in the original's order"
    )]
    pub(crate) fn send(
        &mut self,
        channel_id: Snowflake,
        accepted: Accepted,
        env: &ComposerEnv<'_>,
        confirm: &mut Option<Confirm>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx;
        let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
            return;
        };
        if let Some(reply) = self.by_channel.get_mut(&channel_id)
            .and_then(|draft| draft.reply.as_mut()) {
            reply.recheck_known_target(ctx, channel_id);
        }
        let Some(draft) = self.by_channel.get(&channel_id) else {
            return;
        };
        // Enter in the inline edit saves it (`SaveEdit`); the draft waits.
        if draft.edit.is_some() {
            return;
        }
        let permissions = env.permissions(channel);
        let bypass = permissions.contains(Permissions::BYPASS_SLOWMODE);
        if !bypass && self.slowmode.get(&channel_id).is_some_and(|left| *left > 0) {
            return;
        }

        let rules = env.rules(channel_id);

        // `+:name:` reacts to the reply target or the last message instead.
        if draft.attachments.is_empty()
            && draft.sticker.is_none()
            && let Some(emoji) = reaction_shorthand(&draft.text, &rules)
        {
            let target = draft.reply.map(|reply| reply.message_id).or_else(|| {
                ctx.messages
                    .by_channel
                    .get(&channel_id)
                    .and_then(|messages| {
                        messages
                            .items
                            .iter()
                            .rev()
                            .find(|(_, record)| record.state == MessageState::Sent)
                            .map(|(id, _)| *id)
                    })
            });
            if let Some(message_id) = target {
                effects.api(ApiRequest::AddReaction {
                    channel_id,
                    message_id,
                    emoji: emoji.reaction_emoji(),
                });
                let draft = self.draft(channel_id);
                let sent = (std::mem::take(&mut draft.text), draft.cursor);
                draft.mentions.clear();
                draft.cursor = 0;
                draft.reply = None;
                self.sent_echo.insert(channel_id, sent);
                self.close_autocomplete(Some(channel_id));
                self.schedule_save(effects);
            }
            return;
        }

        let mut wire = wire_with(draft, &rules);
        // `/tts hi` with "Enable /tts speech playback" on: "hi", sent as a `/tts` message
        // (`useTextareaSubmit.ts:612-619`); with it off the text goes out as it is.
        let tts = draft.attachments.is_empty()
            && ctx.tts_command
            && match parse_tts(&wire.content) {
                Some(rest) => {
                    wire.content = rest.to_owned();
                    true
                }
                None => false,
            };
        if wire.content.is_empty() && draft.attachments.is_empty() && draft.sticker.is_none() {
            return;
        }
        let limit = resolve_limits(ctx.session, ctx.guilds, ctx.channels, Some(channel_id))
            .max_message_length;
        if wire.length_utf16 > limit as usize {
            return;
        }
        if accepted < Accepted::Token
            && let Some(warning) = auth_tokens::warning(
                ctx.channels,
                &[channel_id],
                &auth_tokens::outgoing_text(&wire.content, &draft.attachments),
                || Held::Send(draft.without_cursors()),
            )
        {
            *confirm = Some(warning);
            return;
        }
        if accepted < Accepted::Everyone
            && needs_mention_confirm(ctx, channel, permissions, &wire.content)
        {
            self.mention_asked = Some(Held::Send(draft.without_cursors()));
            *confirm = Some(Confirm::Everyone { channel_id });
            return;
        }
        if !draft.attachments.is_empty() {
            if self.send_with_files(channel_id, &rules, ctx, effects) {
                let rate = channel.rate_limit_per_user.unwrap_or(0);
                if rate > 0 && !bypass {
                    self.set_slowmode(channel_id, rate, effects);
                }
            }
            return;
        }

        let request = SendMessageRequest {
            content: wire.content,
            message_reference: draft.reply.map(|reply| reply.reference(channel_id)),
            allowed_mentions: wire.allowed_mentions,
            sticker_ids: draft.sticker.iter().map(|sticker| sticker.id).collect(),
            tts,
            ..SendMessageRequest::default()
        };
        let preview = PendingPreview {
            sticker_items: draft
                .sticker
                .iter()
                .map(|sticker| StickerItem {
                    id: sticker.id,
                    name: sticker.name.clone(),
                    animated: sticker.animated,
                })
                .collect(),
            ..PendingPreview::default()
        };
        self.outbox.push((channel_id, request, preview));
        self.finish_text_send(channel_id, effects);
        let rate = channel.rate_limit_per_user.unwrap_or(0);
        if rate > 0 && !bypass {
            self.set_slowmode(channel_id, rate, effects);
        }
    }

    /// Sends `poll` as a message of its own (`sendPoll`, `useMessageSubmission.tsx:179-217`):
    /// it takes the composer's reply and leaves the rest of the draft. Nothing is sent when
    /// [`poll_block`](super::poll_block) or [`prepare_poll`](polls::prepare_poll) refuses it.
    fn send_poll(
        &mut self,
        channel_id: Snowflake,
        poll: &PollCreate,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
            return;
        };
        let bypass = polls::permission_channel(ctx.channels, channel).is_some_and(|permission_channel| {
            ctx.guilds
                .permissions_in(ctx.me.id, permission_channel)
                .contains(Permissions::BYPASS_SLOWMODE)
        });
        if polls::channel_block(ctx.guilds, ctx.channels, ctx.me.id, channel).is_some()
            || (!bypass && self.slowmode.contains_key(&channel_id))
        {
            return;
        }
        let limits = resolve_limits(ctx.session, ctx.guilds, ctx.channels, Some(channel_id));
        let Ok(poll) = polls::prepare_poll(poll, &limits) else {
            return;
        };
        let reply = self
            .by_channel
            .get_mut(&channel_id)
            .and_then(|draft| draft.reply.take())
            .map(|mut reply| {
                reply.recheck_known_target(ctx, channel_id);
                reply
            });
        let preview = PendingPreview {
            poll: Some(Box::new(polls::pending_poll(
                &poll,
                ctx.now,
                polls::moderators_see_votes_in_channels(ctx.channels, channel_id),
            ))),
            ..PendingPreview::default()
        };
        let request = SendMessageRequest {
            message_reference: reply.map(|reply| reply.reference(channel_id)),
            allowed_mentions: reply.map(ReplyTo::allowed_mentions),
            poll: Some(poll),
            ..SendMessageRequest::default()
        };
        self.queue_send(channel_id, request, preview);
        self.typing.sent();
        let rate = channel.rate_limit_per_user.unwrap_or(0);
        if rate > 0 && !bypass {
            self.set_slowmode(channel_id, rate, effects);
        }
    }

    /// A send with files becomes an upload job (Text chat spec §6.2 "Send", "Uploads"):
    /// the draft of `channel_id`, with its files in tray order, is handed to the runtime as
    /// an upload job (multipart, or presigned when the instance says so) that
    /// [`Uploads`](super::Uploads) starts (at once, or after the channel's previous one), its
    /// message is shown as pending under the job's nonce, and the draft is emptied (an
    /// inline edit stays). The job keeps what was sent, for "Try again" and for a cancel,
    /// which puts it back in the draft.
    ///
    /// The content is the draft's text converted by `rules` (`content::wire_with`, the
    /// inline edit left aside), with its `allowed_mentions`. Nothing happens without files,
    /// for a channel the client does not know, or when the text is over the length limit;
    /// returns whether the job started. [`send`](Self::send) calls it after its own checks,
    /// for a drop with Shift (`FilePurpose::AttachAndSend`) too (#355); the Foundation path
    /// (`legacy_send`) calls it directly.
    pub(crate) fn send_with_files(
        &mut self,
        channel_id: Snowflake,
        rules: &ConvertRules,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) -> bool {
        let Some(draft) = self.by_channel.get_mut(&channel_id) else {
            return false;
        };
        if draft.attachments.is_empty() {
            return false;
        }
        let Some((provisional, created_at)) = ctx.messages.provisional(channel_id, ctx.channels)
        else {
            tracing::debug!(%channel_id, "not sending files to an unknown channel");
            return false;
        };
        let limits = resolve_limits(ctx.session, ctx.guilds, ctx.channels, Some(channel_id));
        if let Some(reply) = draft.reply.as_mut() {
            reply.recheck_known_target(ctx, channel_id);
        }
        let edit = draft.edit.take();
        let wire = wire_with(draft, rules);
        if wire.length_utf16 > limits.max_message_length as usize {
            tracing::debug!(%channel_id, "not sending a message over the length limit");
            draft.edit = edit;
            return false;
        }

        let sent = std::mem::take(draft);
        if !sent.text.trim().is_empty() {
            self.sent_echo
                .insert(channel_id, (sent.text.clone(), sent.cursor));
        }
        if edit.is_some() {
            draft.channel_id = channel_id;
            draft.edit = edit;
        } else {
            self.by_channel.remove(&channel_id);
        }
        let content = wire.content;

        let mode = if ctx.session.presigned_uploads {
            UploadPath::Presigned
        } else {
            UploadPath::Multipart
        };
        let nonce = provisional.to_string();
        let attachments = sent
            .attachments
            .iter()
            .zip(0_u32..)
            .map(|(attachment, index)| attachment_payload(attachment, index, mode))
            .collect();
        let request = SendMessageRequest {
            content: content.clone(),
            nonce: nonce.clone(),
            message_reference: sent.reply.map(|reply| reply.reference(channel_id)),
            allowed_mentions: wire.allowed_mentions,
            attachments,
            sticker_ids: sent.sticker.iter().map(|sticker| sticker.id).collect(),
            ..SendMessageRequest::default()
        };
        let files: Vec<FileRef> = sent
            .attachments
            .iter()
            .map(|attachment| attachment.file.clone())
            .collect();
        let spec = UploadJobSpec {
            nonce: nonce.clone(),
            channel_id,
            request,
            files: files.clone(),
            mode,
        };
        // The uploads reducer starts the job when it takes it over: at once, or after the
        // channel's previous send with files ("Send file messages in order").

        let reference = sent.reply.map(|reply| MessageReference {
            channel_id,
            message_id: Some(reply.message_id),
            guild_id: None,
            r#type: 0,
        });
        let message = Message {
            id: provisional,
            channel_id,
            author: ctx.me.partial(),
            r#type: if reference.is_some() {
                MessageType::Reply
            } else {
                MessageType::Default
            },
            flags: 0,
            content,
            timestamp: created_at,
            edited_timestamp: None,
            pinned: false,
            mention_everyone: false,
            tts: false,
            mentions: Vec::new(),
            mention_roles: Vec::new(),
            attachments: Vec::new(),
            embeds: Vec::new(),
            reactions: Vec::new(),
            sticker_items: Vec::new(),
            message_snapshots: Vec::new(),
            thread: None,
            mention_channels: Vec::new(),
            message_reference: reference,
            referenced_message: None,
            nonce: Some(nonce.clone()),
            call: None,
            poll: None,
            webhook_id: None,
        };
        let total = files.iter().map(|file| file.size).sum();
        self.started.push(StartedUpload {
            job: UploadJob {
                nonce,
                channel_id,
                files,
                sent: 0,
                total,
                state: UploadState::Uploading,
                spec,
                draft: sent,
                voice: None,
            },
            message,
        });
        self.typing.sent();
        self.close_autocomplete(Some(channel_id));
        self.schedule_save(effects);
        true
    }

    /// A voice message (voice messages spec §9.1, §3.5): the encoded `file` becomes an upload
    /// job of its own, beside the draft (which it leaves as it is): `content` empty,
    /// `flags: VOICE_MESSAGE`, one attachment named and titled as the file, with
    /// `duration = max(1, round(duration_s))` and the base64 `waveform`; the presigned path
    /// also says the size and the content type (`audio/mp4`). The pending message shows with
    /// the flag, the job knows its file ([`UploadJob::voice`]) and the channel's slowmode
    /// starts as after any send. Returns whether the job started (not for a channel the
    /// client does not know).
    pub(crate) fn send_voice_message(
        &mut self,
        channel_id: Snowflake,
        file: FileRef,
        duration_s: f64,
        waveform: String,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) -> bool {
        let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
            return false;
        };
        let Some((provisional, created_at)) = ctx.messages.provisional(channel_id, ctx.channels)
        else {
            return false;
        };
        let mode = if ctx.session.presigned_uploads {
            UploadPath::Presigned
        } else {
            UploadPath::Multipart
        };
        let nonce = provisional.to_string();
        let attachment = PendingAttachment {
            file: file.clone(),
            filename: file.name.clone(),
            description: None,
            spoiler: false,
        };
        let mut payload = attachment_payload(&attachment, 0, mode);
        payload.duration = Some(voice_duration(duration_s));
        payload.waveform = Some(waveform);
        let request = SendMessageRequest {
            content: String::new(),
            nonce: nonce.clone(),
            flags: Some(MessageFlags::VOICE_MESSAGE.bits()),
            attachments: vec![payload],
            ..SendMessageRequest::default()
        };
        let files = vec![file.clone()];
        let spec = UploadJobSpec {
            nonce: nonce.clone(),
            channel_id,
            request,
            files: files.clone(),
            mode,
        };
        let message = Message {
            id: provisional,
            channel_id,
            author: ctx.me.partial(),
            r#type: MessageType::Default,
            flags: MessageFlags::VOICE_MESSAGE.bits(),
            content: String::new(),
            timestamp: created_at,
            edited_timestamp: None,
            pinned: false,
            mention_everyone: false,
            tts: false,
            mentions: Vec::new(),
            mention_roles: Vec::new(),
            attachments: Vec::new(),
            embeds: Vec::new(),
            reactions: Vec::new(),
            sticker_items: Vec::new(),
            message_snapshots: Vec::new(),
            thread: None,
            mention_channels: Vec::new(),
            message_reference: None,
            referenced_message: None,
            nonce: Some(nonce.clone()),
            call: None,
            poll: None,
            webhook_id: None,
        };
        self.started.push(StartedUpload {
            job: UploadJob {
                nonce,
                channel_id,
                files,
                sent: 0,
                total: file.size,
                state: UploadState::Uploading,
                spec,
                // Nothing of the draft went: a cancel puts nothing back (spec §9.2).
                draft: Draft::new(channel_id),
                voice: Some(VoiceNoteFile { file }),
            },
            message,
        });
        let permissions = ctx.guilds.permissions_in(ctx.me.id, channel);
        let rate = channel.rate_limit_per_user.unwrap_or(0);
        if rate > 0 && !permissions.contains(Permissions::BYPASS_SLOWMODE) {
            self.set_slowmode(channel_id, rate, effects);
        }
        true
    }

    fn set_slowmode(&mut self, channel_id: Snowflake, seconds: u32, effects: &mut Effects<'_>) {
        if seconds == 0 {
            self.slowmode.remove(&channel_id);
            return;
        }
        self.slowmode.insert(channel_id, seconds);
        if self.slowmode_tick.is_none() {
            self.slowmode_tick = Some(effects.schedule(SLOWMODE_TICK));
        }
    }

    fn on_timer(&mut self, timer: TimerId, effects: &mut Effects<'_>) {
        if self.typing.on_timer(timer, effects) {
            return;
        }
        if self.slowmode_tick == Some(timer) {
            self.slowmode_tick = None;
            self.slowmode.retain(|_, left| {
                *left = left.saturating_sub(1);
                *left > 0
            });
            if !self.slowmode.is_empty() {
                self.slowmode_tick = Some(effects.schedule(SLOWMODE_TICK));
            }
            return;
        }
        if self.draft_save == Some(timer) {
            self.draft_save = None;
            self.drafts_due = true;
        }
    }

    pub(crate) fn schedule_save(&mut self, effects: &mut Effects<'_>) {
        self.draft_save = Some(effects.schedule(DRAFT_SAVE_DELAY));
    }

    /// The drafts to write, once [`DRAFT_SAVE_DELAY`] has passed since the last change.
    pub(crate) fn take_due_drafts(&mut self) -> Option<BTreeMap<Snowflake, String>> {
        if !std::mem::take(&mut self.drafts_due) {
            return None;
        }
        Some(
            self.by_channel
                .iter()
                .filter(|(_, draft)| !draft.text.trim().is_empty())
                .map(|(channel, draft)| (*channel, draft.text.clone()))
                .collect(),
        )
    }

    /// Takes in the drafts saved by an earlier run (at login); drafts typed since win.
    pub(crate) fn load_drafts(&mut self, drafts: &BTreeMap<Snowflake, String>) {
        for (channel_id, text) in drafts {
            let draft = self.draft(*channel_id);
            if draft.text.is_empty() {
                draft.text.clone_from(text);
                draft.cursor = text.len();
            }
        }
    }

    /// Queues a send prepared elsewhere (a sticker, saved media or GIF from the pickers,
    /// #374): `Messages` shows it as pending like the composer's own.
    pub(crate) fn queue_send(
        &mut self,
        channel_id: Snowflake,
        request: SendMessageRequest,
        preview: PendingPreview,
    ) {
        self.outbox.push((channel_id, request, preview));
    }

    /// The sends this event prepared, for `Messages`.
    pub(crate) fn take_outbox(&mut self) -> Vec<(Snowflake, SendMessageRequest, PendingPreview)> {
        std::mem::take(&mut self.outbox)
    }
}

/// An upload job [`Composers::send_with_files`] started during the current event, with the
/// message to show for it; [`Uploads`](super::Uploads) takes it over in the same event.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StartedUpload {
    pub job: UploadJob,
    pub message: Message,
}

/// The metadata of the file at `index` of a send (`MessageAttachmentUtils.ts:29-38`): the
/// name is the title too, a spoiler gets the `SPOILER_` prefix and `IS_SPOILER`; the
/// presigned path also says the size and type (`upload_filename` is the runtime's, from the
/// presign answer).
pub(crate) fn attachment_payload(
    attachment: &PendingAttachment,
    index: u32,
    mode: UploadPath,
) -> AttachmentPayload {
    let filename = if attachment.spoiler {
        format!("{SPOILER_PREFIX}{}", attachment.filename)
    } else {
        attachment.filename.clone()
    };
    let presigned = mode == UploadPath::Presigned;
    AttachmentPayload {
        id: AttachmentPayloadId::Index(index),
        title: Some(filename.clone()),
        filename,
        upload_filename: None,
        file_size: presigned.then_some(attachment.file.size),
        content_type: presigned.then(|| attachment.file.content_type.clone()),
        description: attachment.description.clone(),
        flags: if attachment.spoiler {
            AttachmentFlags::IS_SPOILER.bits()
        } else {
            0
        },
        duration: None,
        waveform: None,
    }
}

/// A voice message's `duration`: whole seconds, rounded, at least 1 (`Math.max(1,
/// Math.round(sliceDurationSeconds))`, `VoiceMessageRecordingUtils.ts:97`).
fn voice_duration(seconds: f64) -> u32 {
    if !seconds.is_finite() || seconds <= 1.0 {
        return 1;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "finite, at least 1, clamped to the u32 range"
    )]
    let whole = seconds.round().min(f64::from(u32::MAX)) as u32;
    whole.max(1)
}

fn latest_editable<'a>(ctx: &'a ChatCtx<'_>, channel: Snowflake) -> Option<(Snowflake, &'a str)> {
    ctx.messages
        .by_channel
        .get(&channel)?
        .items
        .keys()
        .rev()
        .find_map(|&id| editable(ctx, channel, id).map(|content| (id, content)))
}

/// The content of `message_id` in `channel_id` when the user may edit it: their own, sent
/// (not pending or failed), a plain message or a reply without a poll.
fn editable<'a>(
    ctx: &'a ChatCtx<'_>,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Option<&'a str> {
    let record = ctx
        .messages
        .by_channel
        .get(&channel_id)?
        .items
        .get(&message_id)?;
    let ok = record.state == MessageState::Sent
        && record.message.author.id == ctx.me.id
        && record.message.poll.is_none()
        && record.message.message_snapshots.is_empty()
        && matches!(
            record.message.r#type,
            MessageType::Default | MessageType::Reply
        );
    ok.then_some(record.message.content.as_str())
}

/// An ordinary bot's author remains mentionable; a webhook or the current user does not.
fn reply_author_can_mention(message: &Message, me: Snowflake) -> bool {
    message.author.id != me && message.webhook_id.is_none()
}

/// Eligibility for a new reply or when answering a mention control.
fn reply_can_mention(ctx: &ChatCtx<'_>, channel_id: Snowflake, message_id: Snowflake) -> bool {
    let Some(channel) = ctx.channels.by_id.get(&channel_id) else { return false; };
    if channel.guild_id.is_none() { return false; }
    ctx.messages
        .by_channel
        .get(&channel_id)
        .and_then(|messages| messages.items.get(&message_id))
        .filter(|record| record.state == MessageState::Sent)
        .is_some_and(|record| reply_author_can_mention(&record.message, ctx.me.id))
}

/// What a message's author prefers for replies: their choice for the guild, else for their
/// account. Nothing for the user's own messages, in DMs and for a message that is not loaded.
fn reply_preference(
    ctx: &ChatCtx<'_>,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> MentionReplyFlags {
    let find = || {
        let guild_id = ctx.channels.by_id.get(&channel_id)?.guild_id?;
        let messages = ctx.messages.by_channel.get(&channel_id)?;
        let author = &messages.items.get(&message_id)?.message.author;
        if author.id == ctx.me.id {
            return None;
        }
        let member = ctx
            .guilds
            .by_id
            .get(&guild_id)
            .and_then(|guild| guild.members.get(&author.id))
            .map(GuildMember::mention_reply)
            .filter(|flags| flags.default_mention().is_some());
        Some(member.unwrap_or_else(|| ctx.users.get(author.id).unwrap_or(author).mention_reply()))
    };
    find().unwrap_or_default()
}

/// `+:name:` as the whole text (`REACTION_SHORTHAND_PATTERN`, `ReactionShorthandUtils.ts`):
/// the emoji it names.
fn reaction_shorthand(text: &str, rules: &ConvertRules) -> Option<EmojiRef> {
    let name = text
        .trim()
        .strip_prefix("+:")?
        .strip_suffix(':')
        .filter(|name| !name.is_empty() && !name.contains(char::is_whitespace))?;
    let (name, tone) = match name.split_once("::skin-tone-") {
        Some((name, tone)) => (name, Some(tone)),
        None => (name, None),
    };
    if name.contains(':') {
        return None;
    }
    let shortcode = match tone {
        Some(tone) => format!("{name}::skin-tone-{tone}"),
        None => name.to_owned(),
    };
    autocomplete::resolve_shortcode(&shortcode, &rules.custom_emoji)
}

/// Whether the send needs the "mention everyone" confirm (`checkMentionConfirmation` of
/// `useTextareaSubmit.ts`): `@everyone` or `@here` with MENTION_EVERYONE, or a mentionable
/// role, reaching more than [`MENTION_CONFIRM_THRESHOLD`] members of the guild. `@here`
/// counts the guild's members too (online counts are not kept).
fn needs_mention_confirm(
    ctx: &ChatCtx<'_>,
    channel: &Channel,
    permissions: Permissions,
    content: &str,
) -> bool {
    let Some(record) = channel
        .guild_id
        .and_then(|guild| ctx.guilds.by_id.get(&guild))
    else {
        return false;
    };
    let everyone = permissions.contains(Permissions::MENTION_EVERYONE);
    if everyone
        && (content.contains("@everyone") || content.contains("@here"))
        && record.member_count > MENTION_CONFIRM_THRESHOLD
    {
        return true;
    }
    let mut rest = content;
    while let Some(at) = rest.find("<@&") {
        let after = &rest[at + 3..];
        let Some(close) = after.find('>') else { break };
        if let Ok(role_id) = after[..close].parse::<u64>()
            && let Some(role) = record.roles.get(&Snowflake(role_id))
            && role.id != record.guild.id
            && (everyone || role.mentionable)
        {
            let members = record
                .members
                .values()
                .filter(|member| member.roles.contains(&role.id))
                .count();
            if u64::try_from(members).unwrap_or(u64::MAX) > MENTION_CONFIRM_THRESHOLD {
                return true;
            }
        }
        rest = &after[close..];
    }
    false
}

/// The largest character boundary of `text` at or before `at`.
fn clamp_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Replaces `range` of `text` with `insert`, moving the spans after it and dropping those it
/// cuts into; `kind` records a span over the inserted text.
fn replace(
    text: &mut String,
    mentions: &mut Vec<MentionSpan>,
    range: std::ops::Range<usize>,
    insert: &str,
    kind: Option<MentionKind>,
) {
    let start = clamp_boundary(text, range.start);
    let end = clamp_boundary(text, range.end.max(start));
    let mut new = String::with_capacity(text.len() + insert.len());
    new.push_str(&text[..start]);
    new.push_str(insert);
    new.push_str(&text[end..]);
    adjust_spans(mentions, text, &new);
    *text = new;
    if let Some(kind) = kind {
        let at = mentions
            .iter()
            .position(|span| span.start > start)
            .unwrap_or(mentions.len());
        mentions.insert(
            at,
            MentionSpan {
                start,
                end: start + insert.len(),
                kind,
            },
        );
    }
}

/// Moves the spans of `old` to where they are in `new`: the one changed region is found from
/// the common prefix and suffix; spans before it stay, spans after it move, spans it touches
/// are dropped (the pill was edited).
fn adjust_spans(mentions: &mut Vec<MentionSpan>, old: &str, new: &str) {
    if mentions.is_empty() {
        return;
    }
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let max_suffix = old.len().min(new.len()) - prefix;
    let suffix: usize = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .scan(0, |total, len| {
            *total += len;
            (*total <= max_suffix).then_some(len)
        })
        .sum();
    let old_end = old.len() - suffix;
    let delta = new.len().cast_signed() - old.len().cast_signed();
    mentions.retain_mut(|span| {
        if span.end <= prefix {
            true
        } else if span.start >= old_end {
            span.start = span.start.saturating_add_signed(delta);
            span.end = span.end.saturating_add_signed(delta);
            true
        } else {
            false
        }
    });
}

#[cfg(test)]
mod sed_tests {
    use super::*;

    #[test]
    fn accepts_optional_delimiter_escapes_and_outer_line_breaks() {
        for text in ["s/a/b", "  s/a/b/\r\n", "\u{feff}s/a/b\n"] {
            assert_eq!(
                apply_sed_command("a A a", &parse_sed_command(text).unwrap()),
                "b A a"
            );
        }
        let escaped = parse_sed_command(r"s/a\/b/c\\d\/e/g").unwrap();
        assert_eq!(apply_sed_command("a/b a/b", &escaped), r"c\d/e c\d/e");
        assert_eq!(
            apply_sed_command("ab", &parse_sed_command("s/a/").unwrap()),
            "b"
        );
    }

    #[test]
    fn preserves_internal_line_breaks_and_js_trimming() {
        let command = parse_sed_command("s/old\nline/new\r\nline/g\r\n").unwrap();
        assert_eq!(apply_sed_command("old\nline old\nline", &command), "new\r\nline new\r\nline");
        let command = parse_sed_command("s/a/b\u{2028}c").unwrap();
        assert_eq!(apply_sed_command("a", &command), "b\u{2028}c");
        let command = parse_sed_command("\u{feff}\u{2029}s/a/b ").unwrap();
        assert_eq!(apply_sed_command("a", &command), "b ");
    }

    #[test]
    fn substitution_is_literal_and_global_is_optional() {
        let once = parse_sed_command("s/a/&$1/").expect("valid command");
        assert_eq!(apply_sed_command("a a", &once), "&$1 a");
        let global = parse_sed_command("s/a/b/g").expect("valid command");
        assert_eq!(apply_sed_command("a a", &global), "b b");
    }

    #[test]
    fn global_expansion_respects_the_utf16_limit() {
        let command = parse_sed_command("s/a/🙂/g").expect("valid");
        assert!(command.fits("aa", 4));
        assert!(!command.fits("aa", 3));
    }

    #[test]
    fn malformed_commands_are_not_parsed() {
        for text in [
            "s//replacement/",
            "s/search",
            "\u{85}s/a/b/",
            "s/a/b/ ",
            "s/a/b/c/",
            "s/search/replacement/x",
            "s/search/replacement/gg",
            "S/a/b/",
        ] {
            assert_eq!(parse_sed_command(text), None, "{text:?}");
        }
    }
}
