//! [`Chat`], the text chat part of the store (Text chat spec §6.1), and the instance limits
//! it works within ([`ChatLimits`]).

use std::collections::BTreeSet;

use fluxer_proto::Snowflake;
use fluxer_proto::limits;
use time::UtcOffset;

use super::actions::{Confirm, Forwards};
use super::announcements::Announcements;
use super::attachment_actions::AttachmentActions;
use super::composer::Composers;
use super::dms::Dms;
use super::expressions::Expressions;
use super::forums::Forums;
use super::links::{LinkWarning, Links};
use super::media::MediaPlayback;
use super::navigation::Navigation;
use super::pins::{Inbox, Pins};
use super::polls::Polls;
use super::reactions::ReactionOps;
use super::search::Search;
use super::settings::{ChatSettings, LocalChatSettings, SyncedDisplay};
use super::thread_admin::ThreadAdmin;
use super::threads::Threads;
use super::uploads::Uploads;
use super::video::VideoPlayers;
use super::voice_note::VoiceNoteState;
use crate::app::App;
use crate::channels::Channels;
use crate::guilds::Guilds;
use crate::session::Session;

/// Everything text chat keeps beyond the messages themselves (`app.chat`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chat {
    /// Per channel: the draft, its reply, attachments, pending sticker and inline edit.
    pub composer: Composers,
    /// Sends with files on their way.
    pub uploads: Uploads,
    /// The voice message recorder (sub-project 15).
    pub voice_note: VoiceNoteState,
    /// Guild emoji and stickers, frecency, favourites, skin tone, saved media, GIFs.
    pub expressions: Expressions,
    /// Optimistic reaction changes awaiting the server.
    pub reactions: ReactionOps,
    /// Votes awaiting the server and the list of voters.
    pub polls: Polls,
    /// The pins popout.
    pub pins: Pins,
    pub search: Search,
    /// Jumps, highlights, new-messages markers, where each list is scrolled.
    pub nav: Navigation,
    /// Bookmarks and recent mentions.
    pub inbox: Inbox,
    pub threads: Threads,
    /// Relationships, the friend picker, group DM edits.
    pub dms: Dms,
    /// The local chat settings (from [`LocalSettings::chat`](crate::LocalSettings::chat)).
    pub settings: ChatSettings,
    /// The account's display settings as shown ([`settings::display`](super::settings::display)).
    pub display: SyncedDisplay,
    /// Inline audio playback and the lightbox.
    pub media: MediaPlayback,
    /// Video and GIFV players and the media volume (Text chat 66).
    pub video: VideoPlayers,
    /// The confirm dialog waiting for the user (Text chat 15).
    pub confirm: Option<Confirm>,
    /// Forwards whose comment is still to be sent (Text chat 15).
    pub forwards: Forwards,
    /// Delete, save, copy and forward one attachment (Daily use 22a).
    pub attachments: AttachmentActions,
    /// The text of text and code attachments, for their previews (#377).
    pub text_previews: super::text_previews::TextPreviews,
    /// Forum and media channels (Text chat 38, 39).
    pub forums: Forums,
    /// Publish and Follow (Text chat 38, 40).
    pub announcements: Announcements,
    /// The thread browser, menu and settings (Text chat 38, 40).
    pub thread_admin: ThreadAdmin,
    /// The trusted domains (Text chat 38; the account's since Daily use 22c).
    pub links: Links,
    /// The external-link warning waiting for the user (Text chat 38).
    pub link_warning: Option<LinkWarning>,
}

impl Chat {
    /// Forgets everything of the account that logged out; the local settings (the chat
    /// settings, the trusted domains not merged into the account's yet, "Don't show again" on the publish nudge, the recent
    /// searches, the forums' archived-post filters and the offset search dates are read in), the media volume and the playback rates stay.
    pub(crate) fn clear_account(&mut self) {
        let settings = std::mem::take(&mut self.settings);
        let volume = self.video.volume;
        let rates = self.media.rates;
        let links = std::mem::take(&mut self.links).into_local();
        let hide_nudge = self.announcements.hide_nudge;
        let recent_searches = std::mem::take(&mut self.search.recent);
        let utc_offset = self.search.utc_offset;
        let forum_filters = std::mem::take(&mut self.forums.filters);
        *self = Self {
            settings,
            links,
            ..Self::default()
        };
        self.video.load_volume(volume);
        self.media.load_rates(rates);
        self.announcements.hide_nudge = hide_nudge;
        self.search.recent = recent_searches;
        self.search.utc_offset = utc_offset;
        self.forums.filters = forum_filters;
    }

    /// Takes over what the settings file holds for text chat, at startup, and the offset
    /// search dates are read in (#315).
    pub(crate) fn load_local(&mut self, local: &LocalChatSettings, utc_offset: UtcOffset) {
        self.settings.clone_from(&local.settings);
        self.search.recent.clone_from(&local.recent_searches);
        self.search.utc_offset = utc_offset;
        self.links.load_local(&local.trusted_domains);
        self.announcements.hide_nudge = local.hide_crosspost_nudge;
        self.forums.filters.clone_from(&local.forum_filters);
    }
}

/// Instance limits text chat enforces, resolved for the logged-in user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChatLimits {
    /// `max_message_length`, in UTF-16 code units.
    pub max_message_length: u32,
    /// `max_attachment_file_size`, in bytes.
    pub max_attachment_size: u64,
    /// `max_attachments_per_message`.
    pub max_attachments: u32,
    /// `max_reactions_per_message`: distinct emoji on one message.
    pub max_reactions: u32,
    /// `max_bookmarks`.
    pub max_bookmarks: u32,
    /// `max_favorite_memes`.
    pub max_memes: u32,
    /// `max_group_dm_recipients`.
    pub max_group_dm_recipients: u32,
    /// `max_voice_message_duration`, in whole seconds (voice messages spec §5.4).
    pub max_voice_message_duration: u32,
    /// `max_poll_question_length`, in characters.
    pub max_poll_question: u32,
    /// `max_poll_answers`.
    pub max_poll_answers: u32,
    /// `max_poll_answer_length`, in characters.
    pub max_poll_answer: u32,
    /// `max_poll_duration_hours`.
    pub max_poll_hours: u32,
}

impl Default for ChatLimits {
    /// `DEFAULT_RESTRICTED_LIMITS` of the fork's `packages/limits/src/LimitDefaults.ts`
    /// (values from `packages/constants/src/LimitConstants.ts`): what a user without premium
    /// gets when the instance says nothing.
    fn default() -> Self {
        Self {
            max_message_length: 2000,
            max_attachment_size: 25 * 1024 * 1024,
            max_attachments: 10,
            max_reactions: 30,
            max_bookmarks: 50,
            max_memes: 50,
            max_group_dm_recipients: 50,
            // `LimitResolver.resolve({key: 'max_voice_message_duration', fallback: 1200})`
            // (`VoiceMessageRecorder.tsx:164-167`).
            max_voice_message_duration: 1200,
            max_poll_question: 300,
            max_poll_answers: 10,
            max_poll_answer: 55,
            max_poll_hours: 768,
        }
    }
}

/// The chat limits of the logged-in user: each key resolved against the instance's limits
/// (`WellKnown.limits`), with the [`ChatLimits::default`] value when the instance does not
/// set it or sets something unusable (not finite, negative), as the original's
/// `LimitResolver.resolve` falls back. Guild features come from the selected channel's guild.
///
/// The user's traits are the signed-in account's ([`Session::traits`]), so a rule of the
/// instance by trait (`premium`, ...) applies to an account that has it.
#[must_use]
pub fn limits(app: &App) -> ChatLimits {
    resolve_limits(
        &app.session,
        &app.guilds,
        &app.channels,
        app.ui.selected_channel,
    )
}

/// [`limits`] with the guild features of `channel`'s guild, for the reducers (which see the
/// store's parts, not the [`App`]).
pub(crate) fn resolve_limits(
    session: &Session,
    guilds: &Guilds,
    channels: &Channels,
    channel: Option<Snowflake>,
) -> ChatLimits {
    let defaults = ChatLimits::default();
    let Some(config) = session.limits.as_deref() else {
        return defaults;
    };
    let traits = session.traits();
    let features: BTreeSet<String> = channel
        .and_then(|channel| channels.by_id.get(&channel))
        .and_then(|channel| channel.guild_id)
        .and_then(|guild| guilds.by_id.get(&guild))
        .map(|record| record.guild.features.iter().cloned().collect())
        .unwrap_or_default();
    let resolve = |key: &str| {
        limits::resolve(config, key, &traits, &features)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(f64::floor)
    };
    let as_u32 = |key: &str, fallback: u32| {
        resolve(key).map_or(fallback, |value| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "finite, non-negative and clamped to the u32 range"
            )]
            let value = value.min(f64::from(u32::MAX)) as u32;
            value
        })
    };
    let max_attachment_size =
        resolve("max_attachment_file_size").map_or(defaults.max_attachment_size, |value| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "finite, non-negative; `as` saturates at u64::MAX"
            )]
            let value = value as u64;
            value
        });
    ChatLimits {
        max_message_length: as_u32("max_message_length", defaults.max_message_length),
        max_attachment_size,
        max_attachments: as_u32("max_attachments_per_message", defaults.max_attachments),
        max_reactions: as_u32("max_reactions_per_message", defaults.max_reactions),
        max_bookmarks: as_u32("max_bookmarks", defaults.max_bookmarks),
        max_memes: as_u32("max_favorite_memes", defaults.max_memes),
        max_group_dm_recipients: as_u32(
            "max_group_dm_recipients",
            defaults.max_group_dm_recipients,
        ),
        max_voice_message_duration: as_u32(
            fluxer_proto::limits::MAX_VOICE_MESSAGE_DURATION,
            defaults.max_voice_message_duration,
        ),
        max_poll_question: as_u32("max_poll_question_length", defaults.max_poll_question),
        max_poll_answers: as_u32("max_poll_answers", defaults.max_poll_answers),
        max_poll_answer: as_u32("max_poll_answer_length", defaults.max_poll_answer),
        max_poll_hours: as_u32("max_poll_duration_hours", defaults.max_poll_hours),
    }
}
