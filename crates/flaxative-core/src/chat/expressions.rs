//! Emoji, stickers, saved media and GIFs (Text chat spec §6.2 "Expressions", §3.4): the
//! guilds' expressions, frecency, favourites, the skin tone, the saved media, the GIF
//! picker, and the synced preferences that carry the picker data between devices.
//!
//! - **Guild expressions** come with `READY`, `GUILD_CREATE` and `GUILD_SYNC` and are
//!   replaced whole by `GUILD_EMOJIS_UPDATE` / `GUILD_STICKERS_UPDATE`.
//! - **Usability** ([`usable`]) is the original's `checkEmojiAvailability`
//!   (`feat/expressions/utils/ExpressionPermissionUtils.ts`): an emoji of the channel's own
//!   guild always; another guild's with `USE_EXTERNAL_EMOJIS` there and the instance's
//!   `feature_global_expressions` limit (premium); in a DM with the global expressions only.
//!   Stickers the same with `USE_EXTERNAL_STICKERS`.
//! - **Frecency** (`feat/emoji/state/UsageFrecency.ts`) counts an emoji picked into the
//!   composer or as a reaction, a sticker and a saved media item picked, and the emoji of every
//!   message this client sent (custom `<:name:id>` and Unicode); an emoji picked into the
//!   composer counts once, not again when it is sent.
//! - **Synced preferences** (`user_settings.synced_preferences`, Text chat spec §3.1): the
//!   emoji, sticker and saved-media usage, the favourite emoji, the skin tone, the favourite
//!   GIFs and the soundboard favourites (#92). A snapshot (`READY`, `USER_SETTINGS_UPDATE`,
//!   a patch answer) replaces each part another device changed, the usage being merged as
//!   the original's `mergeWireUsageMaps`; a part it left as it was keeps the local value and
//!   its pending change, so echoes, other settings' updates and a re-identify undo nothing;
//!   a write that fails leaves its change pending. The soundboard takes its favourites from
//!   here ([`Expressions::take_soundboard_adopt`]); favourites kept on this machine before
//!   they were ever synced are written up once (the local settings remember that the list
//!   has been in step, so an empty list from another device wins afterwards). A local change
//!   is written 1.5 s after the last one (`USAGE_SYNC_DEBOUNCE_MS`) with
//!   `PATCH /users/@me/settings`, built on the last snapshot with
//!   [`SyncedPreferences::encode`], which copies every field this client did not change byte
//!   for byte. A snapshot that cannot be read is never written over.
//! - **GIFs**: search debounced 350 ms (at most 1000 ms after the first keystroke),
//!   suggestions 250 ms (900 ms), the skeleton shown when results take over 800 ms, the
//!   featured GIFs fetched once per session; a pick registers the share and sends the GIF's
//!   page URL, or (Shift, or auto-send off) appends it to the draft.
//!
//! The store has no clock (it is pure). Frecency needs one, so "now" is the newest moment the
//! store has evidence of: the newest message id (a snowflake carries its creation time) of any
//! channel or event, and the newest use in the synced usage. It lags the wall clock while
//! nothing happens, by an amount that hardly matters for scores that halve every week.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

use flaxative_emoji::{
    Category, Frecency, MatchTier, SkinTone, compare_names, dataset, match_tier, normalize_query,
};
use fluxer_proto::limits;
use fluxer_proto::models::{
    FavoriteMeme, Gif, GifCategory, GifFeatured, GuildEmoji, GuildSticker, SendMessageRequest,
    StickerItem, UserSettings,
};
use fluxer_proto::prefs::{FavoriteGifEntry, SyncedPreferences, UsageStat};
use fluxer_proto::{
    Attachment, Channel, GatewayEvent, GuildReadyData, Message, Permissions, Snowflake,
};

use super::composer::{Composers, Draft, StickerRef};
use super::port::{EmojiRef, GifRef, GifView, PickTarget, UploadEvent};
use super::settings::ChatSettings;
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::effect::ApiRequest;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::{EffectId, TimerId};
use crate::messages::PendingPreview;
use crate::session::Session;
use crate::settings::{PickerOutcome, PickerParts};
use crate::voice::soundboard::SoundboardPrefs;

/// Writes of the synced preferences wait this long after the last change
/// (`USAGE_SYNC_DEBOUNCE_MS` of `feat/emoji/state/EmojiPicker.ts`).
pub const PREFS_DEBOUNCE: Duration = Duration::from_millis(1500);
/// "Frequently used" shows at most this many emoji (`MAX_FRECENT_EMOJIS`).
pub const MAX_FRECENT_EMOJIS: usize = 42;
/// At most this many favourite emoji (`MAX_FAVORITE_EMOJIS`).
pub const MAX_FAVORITE_EMOJIS: usize = 500;
/// At most this many folded emoji picker sections (`MAX_COLLAPSED_CATEGORIES`).
pub const MAX_COLLAPSED_SECTIONS: usize = 200;
/// GIF search waits this long after the last keystroke…
pub const GIF_SEARCH_DEBOUNCE: Duration = Duration::from_millis(350);
/// …but no longer than this after the first one.
pub const GIF_SEARCH_MAX_WAIT: Duration = Duration::from_millis(1000);
/// GIF suggestions wait this long after the last keystroke…
pub const GIF_SUGGEST_DEBOUNCE: Duration = Duration::from_millis(250);
/// …but no longer than this after the first one.
pub const GIF_SUGGEST_MAX_WAIT: Duration = Duration::from_millis(900);
/// The GIF grid shows its skeleton when results take longer than this.
pub const GIF_SKELETON_DELAY: Duration = Duration::from_millis(800);
/// The locale sent with GIF requests when the account's settings name none.
const DEFAULT_LOCALE: &str = "en-US";
/// Usage key prefixes of emoji (`UNICODE_EMOJI_USAGE_KEY_PREFIX`,
/// `CUSTOM_EMOJI_USAGE_KEY_PREFIX`).
const UNICODE_PREFIX: &str = "unicode:";
const CUSTOM_PREFIX: &str = "custom:";
/// The longest Unicode emoji sequence looked for in sent text, in characters.
const MAX_EMOJI_CHARS: usize = 16;

/// Everything the pickers and the autocomplete draw from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Expressions {
    /// Each guild's custom emoji.
    pub guild_emojis: HashMap<Snowflake, Vec<GuildEmoji>>,
    /// Each guild's stickers.
    pub guild_stickers: HashMap<Snowflake, Vec<GuildSticker>>,
    /// Emoji use, keyed `unicode:{name}` or `custom:{guild}:{id}`.
    pub frecency: Frecency,
    /// Sticker use, keyed `{guild}:{id}` (`StickerPicker.getStickerKey`).
    pub sticker_frecency: Frecency,
    /// Saved media use, keyed by the item's id (`MemesPicker.trackMemeUsage`).
    pub meme_frecency: Frecency,
    /// Favourite emoji keys, in the user's order.
    pub favorite_emojis: Vec<String>,
    /// The emoji picker's folded sections, by section id (`EmojiPicker.collapsedCategories`,
    /// synced as `emoji_picker.collapsed_category_ids`, #414).
    pub collapsed_emoji_sections: Vec<String>,
    /// The sticker picker's folded sections (`StickerPicker.collapsedCategories`:
    /// `frequently-used` or a guild id, synced as `sticker_picker.collapsed_category_ids`,
    /// #414).
    pub collapsed_sticker_sections: Vec<String>,
    pub skin_tone: SkinTone,
    /// The user's saved media, newest first.
    pub memes: Vec<FavoriteMeme>,
    pub gifs: GifState,
    /// The synced preferences and their write-back.
    pub prefs: PrefsSync,
    /// Keys of emoji picked into each channel's composer and not sent yet: counted when
    /// picked, so not again when the message goes out.
    composer_picks: HashMap<Snowflake, Vec<String>>,
    /// The newest moment seen in events (Unix ms); see the module docs.
    clock_ms: i64,
    /// The soundboard's favourites as of the previous event, to tell a star that changed
    /// them from one the soundboard refused.
    soundboard_seen: Vec<String>,
    /// Soundboard favourites from a snapshot of another device, for the soundboard to take
    /// (see [`Expressions::take_soundboard_adopt`]).
    soundboard_adopt: Option<Vec<String>>,
}

/// The GIF picker's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GifState {
    pub view: GifView,
    /// The search text.
    pub query: String,
    /// Results of the search (or of the category shown).
    pub results: Vec<Gif>,
    /// Fetched once per session.
    pub featured: Option<GifFeatured>,
    /// Fetched when the trending view is first opened.
    pub trending: Vec<Gif>,
    /// Search suggestions for `query`.
    pub suggestions: Vec<String>,
    pub favorites: Vec<GifRef>,
    /// A search or a fetch for the view is on its way.
    pub loading: bool,
    /// It has been on its way for more than [`GIF_SKELETON_DELAY`].
    pub loading_skeleton: bool,
    /// The favourites as the synced preferences hold them, each kept whole so a write-back
    /// loses nothing of an entry another client wrote.
    favorite_entries: Vec<FavoriteGifEntry>,
    search_debounce: Option<TimerId>,
    search_max: Option<TimerId>,
    suggest_debounce: Option<TimerId>,
    suggest_max: Option<TimerId>,
    skeleton_timer: Option<TimerId>,
    search_request: Option<EffectId>,
    featured_request: Option<EffectId>,
    trending_request: Option<EffectId>,
}

/// The synced preferences: the last snapshot from the server and the pending write.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrefsSync {
    /// The last snapshot received or written: what every write is built on. `None` before
    /// `READY`, and while the account's snapshot cannot be read.
    pub base: Option<SyncedPreferences>,
    /// The account's snapshot could not be read: nothing is written until a readable one
    /// arrives (writing would clobber the other devices' preferences).
    pub unreadable: bool,
    /// What changed here and is not written yet.
    pub dirty: PrefsFields,
    /// The debounce timer of the next write.
    timer: Option<TimerId>,
    /// The writes not answered yet, oldest first.
    in_flight: Vec<PrefsWrite>,
    /// The write made on this event, for the settings queue to send (#1212).
    outbox: Option<(u64, PickerParts)>,
    /// The ticket of the next write.
    next_ticket: u64,
}

/// A write of the synced preferences on its way (through the settings queue, #1212):
/// [`PrefsSync::base`] already holds what it wrote (so its echo undoes nothing), and this
/// holds what to go back to if it is refused.
#[derive(Clone, Debug, PartialEq)]
struct PrefsWrite {
    /// The queue's ticket for it.
    ticket: u64,
    /// The parts it wrote.
    fields: PrefsFields,
    /// The snapshot it was built on.
    before: SyncedPreferences,
}

/// The parts of the synced preferences this client changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per part of the snapshot"
)]
pub struct PrefsFields {
    /// `emoji_picker.usage`.
    pub emoji_usage: bool,
    /// `emoji_picker.favorite_emoji_ids`.
    pub emoji_favorites: bool,
    /// `emoji_picker.collapsed_category_ids`.
    pub emoji_collapsed: bool,
    /// `sticker_picker.collapsed_category_ids`.
    pub sticker_collapsed: bool,
    /// `sticker_picker.usage`.
    pub sticker_usage: bool,
    /// `memes_picker.usage`.
    pub meme_usage: bool,
    /// `emoji.skin_tone`.
    pub skin_tone: bool,
    /// `favorite_gifs.entries`.
    pub favorite_gifs: bool,
    /// `soundboard_picker.favorite_sound_keys`.
    pub soundboard: bool,
}

impl PrefsFields {
    fn any(self) -> bool {
        self != Self::default()
    }
}

/// Whether the user may use an emoji or a sticker in a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Usability {
    Yes,
    /// Another guild's (or any custom one in a DM): needs the instance's global expressions
    /// (premium).
    NeedsPremium,
    /// Another guild's, and the channel denies `USE_EXTERNAL_EMOJIS` / `USE_EXTERNAL_STICKERS`.
    NeedsPermission,
}

impl Expressions {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        composer: &mut Composers,
        settings: &ChatSettings,
        effects: &mut Effects<'_>,
    ) {
        self.observe_time(event);
        match event {
            CoreEvent::Gateway(dispatch) => self.on_dispatch(dispatch, ctx, effects),
            CoreEvent::Api(result) => self.on_result(result, ctx, effects),
            CoreEvent::User(action) => self.on_action(action, ctx, composer, settings, effects),
            CoreEvent::Upload(UploadEvent::Done { message, .. }) => {
                self.on_sent(message, ctx, effects);
            }
            CoreEvent::Timer(id) => self.on_timer(*id, ctx, effects),
            CoreEvent::EffectFailed { id, .. } => self.gifs.on_failure(*id),
            _ => {}
        }
        let favourites = self
            .soundboard_adopt
            .as_deref()
            .unwrap_or(ctx.soundboard_favourites);
        if self.soundboard_seen.as_slice() != favourites {
            self.soundboard_seen = favourites.to_vec();
        }
    }

    // --- Events ----------------------------------------------------------------------------

    fn on_dispatch(&mut self, event: &GatewayEvent, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        match event {
            GatewayEvent::Ready(ready) => {
                self.guild_emojis.clear();
                self.guild_stickers.clear();
                for guild in &ready.guilds {
                    self.take_snapshot(guild);
                }
                // A re-identify keeps the local changes still waiting for their write.
                self.apply_remote(&ready.user_settings, true, ctx, effects);
                // As the original (`GatewayReady.ts:150`): the saved media come with `READY`.
                self.memes.clone_from(&ready.favorite_memes);
            }
            GatewayEvent::GuildCreate(guild) | GatewayEvent::GuildSync(guild) => {
                self.take_snapshot(guild);
            }
            GatewayEvent::GuildDelete { id, unavailable } => {
                if !*unavailable {
                    self.guild_emojis.remove(id);
                    self.guild_stickers.remove(id);
                }
            }
            GatewayEvent::GuildEmojisUpdate { guild_id, emojis } => {
                self.guild_emojis.insert(*guild_id, emojis.clone());
            }
            GatewayEvent::GuildStickersUpdate { guild_id, stickers } => {
                self.guild_stickers.insert(*guild_id, stickers.clone());
            }
            GatewayEvent::UserSettingsUpdate(settings) => {
                self.apply_remote(settings, false, ctx, effects);
            }
            GatewayEvent::FavoriteMemeCreate(meme) | GatewayEvent::FavoriteMemeUpdate(meme) => {
                self.upsert_meme(meme);
            }
            GatewayEvent::FavoriteMemeDelete { meme_id } => {
                self.memes.retain(|meme| meme.id != *meme_id);
            }
            _ => {}
        }
    }

    fn on_result(&mut self, result: &ApiResult, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        match result {
            ApiResult::Sent { message, .. } => self.on_sent(message, ctx, effects),
            // Every answer of a settings write carries the account's snapshot: the other
            // writers' and the queue's, which carries this store's own writes (#1212).
            ApiResult::UserSettingsPatched { settings, .. }
            | ApiResult::UserSettingsWritten { settings, .. }
            | ApiResult::UserSettingsFetched(settings) => {
                self.apply_remote(settings, false, ctx, effects);
            }
            ApiResult::GuildEmojis { guild_id, emojis } => {
                self.guild_emojis.insert(*guild_id, emojis.clone());
            }
            ApiResult::GuildStickers { guild_id, stickers } => {
                self.guild_stickers.insert(*guild_id, stickers.clone());
            }
            ApiResult::Memes(memes) => self.memes.clone_from(memes),
            ApiResult::MemeSaved(meme) => self.upsert_meme(meme),
            ApiResult::MemeDeleted { meme_id } => self.memes.retain(|meme| meme.id != *meme_id),
            ApiResult::GifsFeatured(featured) => {
                self.gifs.featured_request = None;
                self.gifs.featured = Some((**featured).clone());
                self.gifs.stop_loading();
            }
            ApiResult::GifsTrending(gifs) => {
                self.gifs.trending_request = None;
                self.gifs.trending.clone_from(gifs);
                self.gifs.stop_loading();
            }
            // Answers for an older query than the one shown are dropped.
            ApiResult::GifSearchResults { query, gifs } if *query == self.gifs.query => {
                self.gifs.search_request = None;
                self.gifs.results.clone_from(gifs);
                self.gifs.stop_loading();
            }
            ApiResult::GifSuggestions { query, suggestions } if *query == self.gifs.query => {
                self.gifs.suggestions.clone_from(suggestions);
            }
            _ => {}
        }
    }

    fn on_timer(&mut self, id: TimerId, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        if self.prefs.timer == Some(id) {
            self.prefs.timer = None;
            self.write_prefs(ctx);
            return;
        }
        let locale = locale(ctx);
        self.gifs.on_timer(id, &locale, effects);
    }

    fn on_action(
        &mut self,
        action: &UserAction,
        ctx: &ChatCtx<'_>,
        composer: &mut Composers,
        settings: &ChatSettings,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::PickEmoji { target, emoji, .. } => {
                let key = self.emoji_key(emoji);
                let now = self.now(ctx);
                self.frecency.record(&key, now);
                self.mark(effects, |dirty| dirty.emoji_usage = true);
                // The composer (Text chat 11) inserts it at the cursor and the reaction is
                // Text chat 13's; here it only counts.
                if let PickTarget::Composer { channel_id } = *target {
                    self.composer_picks.entry(channel_id).or_default().push(key);
                }
            }
            UserAction::PickSticker {
                channel_id,
                sticker_id,
            } => self.pick_sticker(*channel_id, *sticker_id, ctx, composer, effects),
            UserAction::PickMeme {
                channel_id,
                meme_id,
            } => self.pick_meme(*channel_id, *meme_id, ctx, composer, effects),
            UserAction::PickGif {
                channel_id,
                gif_id,
                shift,
            } => {
                let send = settings.auto_send_gifs && !*shift;
                self.pick_gif(*channel_id, gif_id, send, ctx, composer, effects);
            }
            UserAction::ToggleFavoriteEmoji(emoji) => {
                let key = self.emoji_key(emoji);
                if let Some(index) = self.favorite_emojis.iter().position(|known| *known == key) {
                    self.favorite_emojis.remove(index);
                } else if self.favorite_emojis.len() < MAX_FAVORITE_EMOJIS {
                    self.favorite_emojis.push(key);
                } else {
                    tracing::warn!("the limit of {MAX_FAVORITE_EMOJIS} favourite emoji is reached");
                    return;
                }
                self.mark(effects, |dirty| dirty.emoji_favorites = true);
            }
            UserAction::ToggleEmojiSection(id) => {
                // `MAX_COLLAPSED_CATEGORIES`: past it, nothing more folds.
                if !toggle_section(&mut self.collapsed_emoji_sections, id) {
                    return;
                }
                self.mark(effects, |dirty| dirty.emoji_collapsed = true);
            }
            UserAction::ToggleStickerSection(id) => {
                if !toggle_section(&mut self.collapsed_sticker_sections, id) {
                    return;
                }
                self.mark(effects, |dirty| dirty.sticker_collapsed = true);
            }
            UserAction::ToggleFavoriteGif(gif) => {
                self.gifs.toggle_favorite(gif);
                self.mark(effects, |dirty| dirty.favorite_gifs = true);
            }
            UserAction::SetSkinTone(tone) => {
                if self.skin_tone != *tone {
                    self.skin_tone = *tone;
                    self.mark(effects, |dirty| dirty.skin_tone = true);
                }
            }
            UserAction::ToggleFavouriteSound(_) => {
                // The soundboard, which runs first, has toggled it (or refused: not a key, or
                // 100 already); the list is in `ctx`.
                if self.soundboard_seen.as_slice() != ctx.soundboard_favourites {
                    self.mark(effects, |dirty| dirty.soundboard = true);
                }
            }
            UserAction::GifSearch(text) => self.gifs.edit_query(text, effects),
            UserAction::OpenGifView(view) => {
                let locale = locale(ctx);
                self.gifs.open_view(view, &locale, effects);
            }
            _ => {}
        }
    }

    // --- Guild expressions and saved media -------------------------------------------------

    /// The emoji and stickers of a `READY` guild or a `GUILD_CREATE`: the snapshot's own
    /// lists, else the guild object's. An outage stub changes nothing.
    fn take_snapshot(&mut self, guild: &GuildReadyData) {
        let Some(properties) = guild.properties.as_ref() else {
            return;
        };
        let emojis = if guild.emojis.is_empty() {
            &properties.emojis
        } else {
            &guild.emojis
        };
        let stickers = if guild.stickers.is_empty() {
            &properties.stickers
        } else {
            &guild.stickers
        };
        self.guild_emojis.insert(guild.id, emojis.clone());
        self.guild_stickers.insert(guild.id, stickers.clone());
    }

    fn upsert_meme(&mut self, meme: &FavoriteMeme) {
        match self.memes.iter_mut().find(|known| known.id == meme.id) {
            Some(known) => *known = meme.clone(),
            None => self.memes.insert(0, meme.clone()),
        }
    }

    /// The guild a custom emoji belongs to, if this client knows it.
    #[must_use]
    pub fn emoji_guild(&self, emoji_id: Snowflake) -> Option<Snowflake> {
        self.guild_emojis
            .iter()
            .find(|(_, emojis)| emojis.iter().any(|emoji| emoji.id == emoji_id))
            .map(|(guild, _)| *guild)
    }

    /// A sticker this client knows, with its guild.
    #[must_use]
    pub fn sticker(&self, sticker_id: Snowflake) -> Option<(Snowflake, &GuildSticker)> {
        self.guild_stickers.iter().find_map(|(guild, stickers)| {
            stickers
                .iter()
                .find(|sticker| sticker.id == sticker_id)
                .map(|sticker| (*guild, sticker))
        })
    }

    /// The frecency key of an emoji (`getEmojiUsageKey`): `unicode:{name}` (the base emoji's
    /// first name, whatever the skin tone) or `custom:{guild}:{id}` (`custom::{id}` for an
    /// emoji of a guild this client does not know).
    #[must_use]
    pub fn emoji_key(&self, emoji: &EmojiRef) -> String {
        match emoji {
            EmojiRef::Unicode(surrogates) => match dataset().by_surrogate(surrogates) {
                Some(found) => format!("{UNICODE_PREFIX}{}", found.name()),
                None => format!("{UNICODE_PREFIX}{surrogates}"),
            },
            EmojiRef::Custom { id, .. } => {
                let guild = self
                    .emoji_guild(*id)
                    .map(|guild| guild.0.to_string())
                    .unwrap_or_default();
                format!("{CUSTOM_PREFIX}{guild}:{}", id.0)
            }
        }
    }

    // --- Picks -----------------------------------------------------------------------------

    fn pick_sticker(
        &mut self,
        channel_id: Snowflake,
        sticker_id: Snowflake,
        ctx: &ChatCtx<'_>,
        composer: &mut Composers,
        effects: &mut Effects<'_>,
    ) {
        let Some((guild_id, sticker)) = self.sticker(sticker_id) else {
            tracing::debug!(%sticker_id, "not sending an unknown sticker");
            return;
        };
        let channel = ctx.channels.by_id.get(&channel_id);
        let usability = availability(
            ctx.session,
            ctx.guilds,
            ctx.me.id,
            guild_id,
            channel,
            Permissions::USE_EXTERNAL_STICKERS,
        );
        if usability != Usability::Yes {
            tracing::debug!(%sticker_id, ?usability, "not sending a sticker the user cannot use");
            return;
        }
        let reference = StickerRef {
            id: sticker.id,
            name: sticker.name.clone(),
            animated: sticker.animated,
        };
        let now = self.now(ctx);
        self.sticker_frecency
            .record(&format!("{}:{}", guild_id.0, sticker_id.0), now);
        self.mark(effects, |dirty| dirty.sticker_usage = true);
        // With text in the composer the sticker waits and goes with it; alone it goes now.
        let has_text = composer
            .by_channel
            .get(&channel_id)
            .is_some_and(|draft| !draft.text.trim().is_empty())
            || ctx
                .ui
                .drafts
                .get(&channel_id)
                .is_some_and(|text| !text.trim().is_empty());
        if has_text {
            composer.draft(channel_id).sticker = Some(reference);
        } else {
            if let Some(draft) = composer.by_channel.get_mut(&channel_id) {
                draft.sticker = None;
                if *draft == Draft::new(channel_id) {
                    composer.by_channel.remove(&channel_id);
                }
            }
            let request = SendMessageRequest {
                sticker_ids: vec![sticker_id],
                ..SendMessageRequest::default()
            };
            // The pending row shows the sticker (`sendOptimisticMessage({stickers})`).
            let preview = PendingPreview {
                sticker_items: vec![StickerItem {
                    id: reference.id,
                    name: reference.name,
                    animated: reference.animated,
                }],
                ..PendingPreview::default()
            };
            Self::send(composer, channel_id, request, preview);
        }
    }

    fn pick_meme(
        &mut self,
        channel_id: Snowflake,
        meme_id: Snowflake,
        ctx: &ChatCtx<'_>,
        composer: &mut Composers,
        effects: &mut Effects<'_>,
    ) {
        let Some(meme) = self.memes.iter().find(|meme| meme.id == meme_id) else {
            tracing::debug!(%meme_id, "not sending unknown saved media");
            return;
        };
        // The pending row shows the file (`UploadingAttachment.fromDescriptor`).
        let preview = PendingPreview {
            attachments: vec![meme_attachment(meme)],
            ..PendingPreview::default()
        };
        let now = self.now(ctx);
        self.meme_frecency.record(&meme_id.0.to_string(), now);
        self.mark(effects, |dirty| dirty.meme_usage = true);
        let request = SendMessageRequest {
            favorite_meme_id: Some(meme_id),
            ..SendMessageRequest::default()
        };
        Self::send(composer, channel_id, request, preview);
    }

    /// A GIF of the picker's lists (by id) or a favourite (by its URL): its page URL is sent
    /// (`send`) or appended to the draft.
    fn pick_gif(
        &mut self,
        channel_id: Snowflake,
        gif_id: &str,
        send: bool,
        ctx: &ChatCtx<'_>,
        composer: &mut Composers,
        effects: &mut Effects<'_>,
    ) {
        let url = if let Some(gif) = self.gifs.find(gif_id) {
            effects.api(ApiRequest::RegisterGifShare {
                id: share_id(gif),
                query: self.gifs.query.clone(),
                locale: locale(ctx),
            });
            gif.url.clone()
        } else if let Some(favorite) = self.gifs.favorites.iter().find(|f| f.url == gif_id) {
            // The original registers no share for a favourite (`favoriteGifLookup`).
            favorite.url.clone()
        } else {
            tracing::debug!("not sending an unknown GIF");
            return;
        };
        if send {
            let request = SendMessageRequest {
                content: url,
                ..SendMessageRequest::default()
            };
            Self::send(composer, channel_id, request, PendingPreview::default());
        } else {
            let draft = composer.draft(channel_id);
            if !draft.text.is_empty() && !draft.text.ends_with(char::is_whitespace) {
                draft.text.push(' ');
            }
            draft.text.push_str(&url);
            draft.cursor = draft.text.len();
            composer.schedule_save(effects);
        }
    }

    /// Sends a message made here (a sticker, saved media, a GIF) through the composer's outbox,
    /// as the composer's own sends go (`sendOptimisticMessage`): `Messages` shows it at once as
    /// pending, sends it under its nonce and marks it failed, with Retry, when the send fails
    /// (#374).
    fn send(
        composer: &mut Composers,
        channel_id: Snowflake,
        request: SendMessageRequest,
        preview: PendingPreview,
    ) {
        composer.queue_send(channel_id, request, preview);
    }

    /// Counts the emoji of a message this client sent, except those counted when they were
    /// picked into the composer.
    fn on_sent(&mut self, message: &Message, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        if message.author.id != ctx.me.id {
            return;
        }
        let mut picked = self
            .composer_picks
            .remove(&message.channel_id)
            .unwrap_or_default();
        let now = self.now(ctx);
        let mut recorded = false;
        for key in self.emoji_keys_in(&message.content) {
            if let Some(index) = picked.iter().position(|known| *known == key) {
                picked.remove(index);
            } else {
                self.frecency.record(&key, now);
                recorded = true;
            }
        }
        if recorded {
            self.mark(effects, |dirty| dirty.emoji_usage = true);
        }
    }

    /// The frecency keys of the emoji in a message's text, in order: custom emoji
    /// (`<:name:id>`, `<a:name:id>`) and the dataset's Unicode emoji.
    fn emoji_keys_in(&self, content: &str) -> Vec<String> {
        let mut keys = Vec::new();
        let mut rest = content;
        while let Some(first) = rest.chars().next() {
            if first == '<'
                && let Some((len, id)) = custom_emoji_at(rest)
            {
                let emoji = EmojiRef::Custom {
                    id,
                    name: String::new(),
                    animated: false,
                };
                keys.push(self.emoji_key(&emoji));
                rest = &rest[len..];
                continue;
            }
            if let Some((len, name)) = unicode_emoji_at(rest) {
                keys.push(format!("{UNICODE_PREFIX}{name}"));
                rest = &rest[len..];
                continue;
            }
            rest = &rest[first.len_utf8()..];
        }
        keys
    }

    // --- Synced preferences ----------------------------------------------------------------

    /// Takes in a snapshot from the server (`READY`, `USER_SETTINGS_UPDATE`, the answer to a
    /// settings patch). On the first of a session it replaces the picker data. Afterwards each
    /// part (a re-identify's `READY` included) is compared with the last snapshot and with
    /// what the writes still on their way were built on: a part another device changed
    /// replaces the local one and drops its local change not written yet; a part that is as
    /// it was keeps the local value and its pending change, which is then written on top of
    /// this snapshot. So neither the echo of this client's own write (which the server
    /// re-encodes, so it need not be byte for byte what was written), nor an update of other
    /// settings, nor a re-identify undoes a change on its way. The usage is replaced on the
    /// first snapshot and merged afterwards (`mergeWireUsageMaps`: per key the larger count
    /// and the later use). Settings without `synced_preferences` say nothing about them and
    /// change nothing.
    fn apply_remote(
        &mut self,
        settings: &UserSettings,
        first: bool,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let present = settings.has_synced_preferences();
        if !first && !present {
            return;
        }
        let prefs = match settings.synced_prefs() {
            Ok(prefs) => prefs,
            Err(error) => {
                tracing::warn!(%error, "the synced preferences cannot be read; not writing them");
                self.prefs.base = None;
                self.prefs.unreadable = true;
                self.prefs.timer = None;
                return;
            }
        };
        self.prefs.unreadable = false;
        // On a re-identify (`READY` with a snapshot already known) the parts are compared
        // as with any other snapshot, so a change waiting for its write stays.
        let previous = self.prefs.base.take();
        let in_flight = std::mem::take(&mut self.prefs.in_flight);
        // A part changed when it differs from the last snapshot and from what every write
        // still on its way was built on (a snapshot sent before the write landed is not
        // another device's change).
        let changed = |written: fn(&PrefsFields) -> bool,
                       part: &dyn Fn(&SyncedPreferences) -> bool|
         -> bool {
            previous.as_ref().is_none_or(part)
                && in_flight
                    .iter()
                    .filter(|write| written(&write.fields))
                    .all(|write| part(&write.before))
        };

        let newest_use = [
            &prefs.emoji_picker.usage,
            &prefs.sticker_picker.usage,
            &prefs.memes_picker.usage,
        ]
        .into_iter()
        .flat_map(BTreeMap::values)
        .map(|stat| stat.last_used_ms)
        .max()
        .unwrap_or(0);
        self.clock_ms = self.clock_ms.max(newest_use);
        let now = self.now(ctx);

        let emoji_usage: BTreeMap<String, (u32, i64)> = usage_map(&prefs.emoji_picker.usage)
            .into_iter()
            .filter(|(key, _)| key.starts_with(UNICODE_PREFIX) || key.starts_with(CUSTOM_PREFIX))
            .collect();
        let sticker_usage = usage_map(&prefs.sticker_picker.usage);
        let meme_usage = usage_map(&prefs.memes_picker.usage);
        if first && previous.is_none() {
            self.frecency = Frecency::load(emoji_usage, now);
            self.sticker_frecency = Frecency::load(sticker_usage, now);
            self.meme_frecency = Frecency::load(meme_usage, now);
        } else {
            self.frecency.merge(&emoji_usage, now);
            self.sticker_frecency.merge(&sticker_usage, now);
            self.meme_frecency.merge(&meme_usage, now);
        }
        if changed(|fields| fields.emoji_favorites, &|base| {
            base.emoji_picker.favorite_emoji_ids != prefs.emoji_picker.favorite_emoji_ids
        }) {
            let mut seen = HashSet::new();
            self.favorite_emojis = prefs
                .emoji_picker
                .favorite_emoji_ids
                .iter()
                .filter(|key| seen.insert(key.as_str()))
                .take(MAX_FAVORITE_EMOJIS)
                .cloned()
                .collect();
            self.prefs.dirty.emoji_favorites = false;
        }
        if changed(|fields| fields.emoji_collapsed, &|base| {
            base.emoji_picker.collapsed_category_ids != prefs.emoji_picker.collapsed_category_ids
        }) {
            let mut seen = HashSet::new();
            self.collapsed_emoji_sections = prefs
                .emoji_picker
                .collapsed_category_ids
                .iter()
                .filter(|id| seen.insert(id.as_str()))
                .take(MAX_COLLAPSED_SECTIONS)
                .cloned()
                .collect();
            self.prefs.dirty.emoji_collapsed = false;
        }
        if changed(|fields| fields.sticker_collapsed, &|base| {
            base.sticker_picker.collapsed_category_ids
                != prefs.sticker_picker.collapsed_category_ids
        }) {
            let mut seen = HashSet::new();
            self.collapsed_sticker_sections = prefs
                .sticker_picker
                .collapsed_category_ids
                .iter()
                .filter(|id| seen.insert(id.as_str()))
                .take(MAX_COLLAPSED_SECTIONS)
                .cloned()
                .collect();
            self.prefs.dirty.sticker_collapsed = false;
        }
        if changed(|fields| fields.skin_tone, &|base| {
            base.skin_tone != prefs.skin_tone
        }) {
            self.skin_tone = SkinTone::from_modifier(&prefs.skin_tone).unwrap_or_default();
            self.prefs.dirty.skin_tone = false;
        }
        if changed(|fields| fields.favorite_gifs, &|base| {
            base.favorite_gifs.entries != prefs.favorite_gifs.entries
        }) {
            self.gifs.set_favorites(&prefs.favorite_gifs.entries);
            self.prefs.dirty.favorite_gifs = false;
        }
        if first
            && !ctx.soundboard_synced
            && prefs.soundboard_favorites.is_empty()
            && !ctx.soundboard_favourites.is_empty()
        {
            // Soundboard favourites this machine kept before they were ever synced stay, and
            // are written up. Once the list has been in step with the account
            // (`soundboard_synced`, kept in the local settings), an empty synced list is
            // another device's and wins.
            self.prefs.dirty.soundboard = true;
        } else if changed(|fields| fields.soundboard, &|base| {
            base.soundboard_favorites != prefs.soundboard_favorites
        }) {
            let synced = SoundboardPrefs {
                favourites: prefs.soundboard_favorites.clone(),
                ..SoundboardPrefs::default()
            }
            .normalized()
            .favourites;
            if synced.as_slice() != ctx.soundboard_favourites {
                self.soundboard_adopt = Some(synced);
            }
            self.prefs.dirty.soundboard = false;
        }
        self.prefs.base = Some(prefs);
        self.prefs.in_flight = in_flight;
        if !self.prefs.dirty.any() {
            self.prefs.timer = None;
        } else if self.prefs.timer.is_none() {
            self.prefs.timer = Some(effects.schedule(PREFS_DEBOUNCE));
        }
    }

    /// The soundboard favourites a snapshot from the server set, for the soundboard to take
    /// after this event (it reduces before the text chat, which decides).
    pub(crate) fn take_soundboard_adopt(&mut self) -> Option<Vec<String>> {
        self.soundboard_adopt.take()
    }

    /// Whether the account's synced soundboard favourites are known to be `local`: a
    /// readable snapshot holds them and no change of them waits to be written or answered.
    pub(crate) fn soundboard_in_step(&self, local: &[String]) -> bool {
        let Some(base) = self.prefs.base.as_ref() else {
            return false;
        };
        let pending = self.prefs.dirty.soundboard
            || self
                .prefs
                .in_flight
                .iter()
                .any(|write| write.fields.soundboard);
        let synced = SoundboardPrefs {
            favourites: base.soundboard_favorites.clone(),
            ..SoundboardPrefs::default()
        }
        .normalized()
        .favourites;
        !pending && synced.as_slice() == local
    }

    /// The settings queue says how a write of this store ended (#1212): taken, it is no
    /// longer on its way (its answer, which follows, is the new snapshot); refused, see
    /// [`on_write_failed`](Self::on_write_failed).
    pub(crate) fn picker_outcome(&mut self, outcome: PickerOutcome) {
        if outcome.accepted {
            self.prefs
                .in_flight
                .retain(|write| write.ticket != outcome.ticket);
        } else {
            self.on_write_failed(outcome.ticket);
        }
    }

    /// The write made on this event, for the settings queue (#1212).
    pub(crate) fn take_picker_write(&mut self) -> Option<(u64, PickerParts)> {
        self.prefs.outbox.take()
    }

    /// A write was refused: the account still has what it was built on. Its parts go back
    /// into the snapshot as the account has them and are pending again, so the next snapshot
    /// does not undo the local change and the next write (after the next change or snapshot)
    /// carries it. Not retried on its own: a write that keeps failing does not loop.
    fn on_write_failed(&mut self, ticket: u64) {
        let Some(index) = self
            .prefs
            .in_flight
            .iter()
            .position(|write| write.ticket == ticket)
        else {
            return;
        };
        let write = self.prefs.in_flight.remove(index);
        if let Some(base) = self.prefs.base.as_mut() {
            let (fields, before) = (write.fields, &write.before);
            if fields.emoji_usage {
                base.emoji_picker
                    .usage
                    .clone_from(&before.emoji_picker.usage);
            }
            if fields.emoji_favorites {
                base.emoji_picker
                    .favorite_emoji_ids
                    .clone_from(&before.emoji_picker.favorite_emoji_ids);
            }
            if fields.emoji_collapsed {
                base.emoji_picker
                    .collapsed_category_ids
                    .clone_from(&before.emoji_picker.collapsed_category_ids);
            }
            if fields.sticker_usage {
                base.sticker_picker
                    .usage
                    .clone_from(&before.sticker_picker.usage);
            }
            if fields.sticker_collapsed {
                base.sticker_picker
                    .collapsed_category_ids
                    .clone_from(&before.sticker_picker.collapsed_category_ids);
            }
            if fields.meme_usage {
                base.memes_picker
                    .usage
                    .clone_from(&before.memes_picker.usage);
            }
            if fields.skin_tone {
                base.skin_tone.clone_from(&before.skin_tone);
            }
            if fields.favorite_gifs {
                base.favorite_gifs
                    .entries
                    .clone_from(&before.favorite_gifs.entries);
            }
            if fields.soundboard {
                base.soundboard_favorites
                    .clone_from(&before.soundboard_favorites);
            }
        }
        let dirty = &mut self.prefs.dirty;
        let fields = write.fields;
        dirty.emoji_usage |= fields.emoji_usage;
        dirty.emoji_favorites |= fields.emoji_favorites;
        dirty.emoji_collapsed |= fields.emoji_collapsed;
        dirty.sticker_usage |= fields.sticker_usage;
        dirty.sticker_collapsed |= fields.sticker_collapsed;
        dirty.meme_usage |= fields.meme_usage;
        dirty.skin_tone |= fields.skin_tone;
        dirty.favorite_gifs |= fields.favorite_gifs;
        dirty.soundboard |= fields.soundboard;
    }

    /// Notes a local change and (re)starts the write's debounce. Nothing is written while
    /// the account's snapshot is unknown or unreadable.
    fn mark(&mut self, effects: &mut Effects<'_>, change: impl FnOnce(&mut PrefsFields)) {
        change(&mut self.prefs.dirty);
        if self.prefs.base.is_some() {
            self.prefs.timer = Some(effects.schedule(PREFS_DEBOUNCE));
        }
    }

    /// Writes the local changes over the last snapshot: only the changed parts are replaced.
    /// The write goes through the settings queue (#1212), which builds the snapshot it sends
    /// on the newest one the server gave, with its base: the parts written here are whole,
    /// so what the queue sends is what was built here, part for part.
    fn write_prefs(&mut self, ctx: &ChatCtx<'_>) {
        let dirty = std::mem::take(&mut self.prefs.dirty);
        let Some(base) = self.prefs.base.as_ref().filter(|_| dirty.any()) else {
            return;
        };
        let mut next = base.clone();
        if dirty.emoji_usage {
            next.emoji_picker.usage = usage_stats(&self.frecency, &base.emoji_picker.usage);
        }
        if dirty.emoji_favorites {
            next.emoji_picker
                .favorite_emoji_ids
                .clone_from(&self.favorite_emojis);
        }
        if dirty.emoji_collapsed {
            next.emoji_picker
                .collapsed_category_ids
                .clone_from(&self.collapsed_emoji_sections);
        }
        if dirty.sticker_usage {
            next.sticker_picker.usage =
                usage_stats(&self.sticker_frecency, &base.sticker_picker.usage);
        }
        if dirty.sticker_collapsed {
            next.sticker_picker
                .collapsed_category_ids
                .clone_from(&self.collapsed_sticker_sections);
        }
        if dirty.meme_usage {
            next.memes_picker.usage = usage_stats(&self.meme_frecency, &base.memes_picker.usage);
        }
        if dirty.skin_tone {
            next.skin_tone = self.skin_tone.modifier().unwrap_or_default().to_owned();
        }
        if dirty.favorite_gifs {
            next.favorite_gifs
                .entries
                .clone_from(&self.gifs.favorite_entries);
        }
        if dirty.soundboard {
            next.soundboard_favorites = ctx.soundboard_favourites.to_vec();
        }
        if next == *base {
            return;
        }
        let parts = PickerParts {
            emoji_usage: dirty.emoji_usage.then(|| next.emoji_picker.usage.clone()),
            favorite_emoji_ids: dirty
                .emoji_favorites
                .then(|| next.emoji_picker.favorite_emoji_ids.clone()),
            emoji_collapsed: dirty
                .emoji_collapsed
                .then(|| next.emoji_picker.collapsed_category_ids.clone()),
            sticker_usage: dirty
                .sticker_usage
                .then(|| next.sticker_picker.usage.clone()),
            sticker_collapsed: dirty
                .sticker_collapsed
                .then(|| next.sticker_picker.collapsed_category_ids.clone()),
            meme_usage: dirty.meme_usage.then(|| next.memes_picker.usage.clone()),
            skin_tone: dirty.skin_tone.then(|| next.skin_tone.clone()),
            favorite_gifs: dirty
                .favorite_gifs
                .then(|| next.favorite_gifs.entries.clone()),
            soundboard_favorites: dirty.soundboard.then(|| next.soundboard_favorites.clone()),
        };
        self.prefs.next_ticket += 1;
        let ticket = self.prefs.next_ticket;
        let before = self.prefs.base.replace(next).unwrap_or_default();
        self.prefs.in_flight.push(PrefsWrite {
            ticket,
            fields: dirty,
            before,
        });
        self.prefs.outbox = Some((ticket, parts));
    }

    // --- Time ------------------------------------------------------------------------------

    fn observe_time(&mut self, event: &CoreEvent) {
        let id = match event {
            CoreEvent::Gateway(GatewayEvent::MessageCreate(message)) => Some(message.id),
            CoreEvent::Api(ApiResult::Sent { message, .. })
            | CoreEvent::Upload(UploadEvent::Done { message, .. }) => Some(message.id),
            _ => None,
        };
        if let Some(id) = id {
            self.clock_ms = self.clock_ms.max(snowflake_ms(id));
        }
    }

    /// "Now", as well as the store can tell (see the module docs).
    fn now(&self, ctx: &ChatCtx<'_>) -> i64 {
        self.now_with(ctx.channels.by_id.values())
    }

    fn now_with<'a>(&self, channels: impl Iterator<Item = &'a Channel>) -> i64 {
        let newest_message = channels
            .filter_map(|channel| channel.last_message_id)
            .max()
            .map_or(0, snowflake_ms);
        let newest_use = [&self.frecency, &self.sticker_frecency, &self.meme_frecency]
            .into_iter()
            .flat_map(|frecency| frecency.entries().values())
            .map(|&(_, last)| last)
            .max()
            .unwrap_or(0);
        self.clock_ms.max(newest_message).max(newest_use)
    }
}

impl GifState {
    fn stop_loading(&mut self) {
        self.loading = false;
        self.loading_skeleton = false;
        self.skeleton_timer = None;
    }

    fn start_loading(&mut self, effects: &mut Effects<'_>) {
        self.loading = true;
        if self.skeleton_timer.is_none() && !self.loading_skeleton {
            self.skeleton_timer = Some(effects.schedule(GIF_SKELETON_DELAY));
        }
    }

    fn on_failure(&mut self, id: EffectId) {
        let mut cleared = false;
        for request in [
            &mut self.search_request,
            &mut self.featured_request,
            &mut self.trending_request,
        ] {
            if *request == Some(id) {
                *request = None;
                cleared = true;
            }
        }
        if cleared {
            self.stop_loading();
        }
    }

    fn on_timer(&mut self, id: TimerId, locale: &str, effects: &mut Effects<'_>) {
        if self.search_debounce == Some(id) || self.search_max == Some(id) {
            self.search_debounce = None;
            self.search_max = None;
            self.search_now(locale, effects);
        } else if self.suggest_debounce == Some(id) || self.suggest_max == Some(id) {
            self.suggest_debounce = None;
            self.suggest_max = None;
            if !self.query.trim().is_empty() {
                effects.api(ApiRequest::SuggestGifs {
                    query: self.query.clone(),
                    locale: locale.to_owned(),
                });
            }
        } else if self.skeleton_timer == Some(id) {
            self.skeleton_timer = None;
            self.loading_skeleton = self.loading;
        }
    }

    fn cancel_debounces(&mut self) {
        self.search_debounce = None;
        self.search_max = None;
        self.suggest_debounce = None;
        self.suggest_max = None;
    }

    /// The search text changed: the search and the suggestions wait for the typing to stop.
    fn edit_query(&mut self, text: &str, effects: &mut Effects<'_>) {
        if *text == self.query {
            return;
        }
        self.query = text.to_owned();
        if text.trim().is_empty() {
            self.results.clear();
            self.suggestions.clear();
            self.cancel_debounces();
            self.search_request = None;
            self.stop_loading();
            return;
        }
        self.search_debounce = Some(effects.schedule(GIF_SEARCH_DEBOUNCE));
        if self.search_max.is_none() {
            self.search_max = Some(effects.schedule(GIF_SEARCH_MAX_WAIT));
        }
        self.suggest_debounce = Some(effects.schedule(GIF_SUGGEST_DEBOUNCE));
        if self.suggest_max.is_none() {
            self.suggest_max = Some(effects.schedule(GIF_SUGGEST_MAX_WAIT));
        }
    }

    fn search_now(&mut self, locale: &str, effects: &mut Effects<'_>) {
        if self.query.trim().is_empty() {
            return;
        }
        self.search_request = Some(effects.api(ApiRequest::SearchGifs {
            query: self.query.clone(),
            locale: locale.to_owned(),
        }));
        self.start_loading(effects);
    }

    fn open_view(&mut self, view: &GifView, locale: &str, effects: &mut Effects<'_>) {
        self.view = view.clone();
        self.cancel_debounces();
        self.suggestions.clear();
        self.results.clear();
        self.search_request = None;
        self.stop_loading();
        match view {
            GifView::Default => {
                self.query.clear();
                if self.featured.is_none() && self.featured_request.is_none() {
                    self.featured_request = Some(effects.api(ApiRequest::FetchGifsFeatured {
                        locale: locale.to_owned(),
                    }));
                    self.start_loading(effects);
                }
            }
            GifView::Trending => {
                self.query.clear();
                if self.trending.is_empty() && self.trending_request.is_none() {
                    self.trending_request = Some(effects.api(ApiRequest::FetchGifsTrending {
                        locale: locale.to_owned(),
                    }));
                    self.start_loading(effects);
                }
            }
            GifView::Favorites => self.query.clear(),
            GifView::Category(term) => {
                self.query.clone_from(term);
                self.search_now(locale, effects);
            }
        }
    }

    fn set_favorites(&mut self, entries: &[FavoriteGifEntry]) {
        self.favorite_entries = entries.to_vec();
        self.favorites = entries.iter().map(gif_ref).collect();
    }

    fn toggle_favorite(&mut self, gif: &GifRef) {
        if let Some(index) = self.favorites.iter().position(|known| known.url == gif.url) {
            self.favorites.remove(index);
            self.favorite_entries.retain(|entry| entry.url != gif.url);
        } else {
            self.favorites.push(gif.clone());
            self.favorite_entries.push(favorite_entry(gif));
        }
    }

    /// A GIF of the lists this picker has, by id (results, trending, featured).
    #[must_use]
    pub fn find(&self, gif_id: &str) -> Option<&Gif> {
        let featured = self.featured.as_ref();
        self.results
            .iter()
            .chain(&self.trending)
            .chain(featured.into_iter().flat_map(|f| f.gifs.iter()))
            .chain(
                featured
                    .into_iter()
                    .flat_map(|f| f.categories.iter())
                    .filter_map(|category| category.gif.as_ref()),
            )
            .find(|gif| gif.id == gif_id)
    }
}

// --- Helpers ---------------------------------------------------------------------------------

fn snowflake_ms(id: Snowflake) -> i64 {
    i64::try_from(id.timestamp_millis()).unwrap_or(i64::MAX)
}

/// The locale of GIF requests: the account's `locale` setting, else `en-US`.
fn locale(ctx: &ChatCtx<'_>) -> String {
    ctx.session
        .user_settings
        .as_ref()
        .and_then(|settings| settings.locale())
        .filter(|locale| !locale.is_empty())
        .unwrap_or(DEFAULT_LOCALE)
        .to_owned()
}

/// `GifSlugUtils.resolveShareId`: the slug, else the id. (The original also takes a slug out
/// of a provider page URL; the server's GIFs carry the slug itself.)
fn share_id(gif: &Gif) -> String {
    let slug = gif.slug.trim();
    if slug.is_empty() || slug.starts_with("http://") || slug.starts_with("https://") {
        gif.id.clone()
    } else {
        slug.to_owned()
    }
}

fn usage_map(usage: &BTreeMap<String, UsageStat>) -> BTreeMap<String, (u32, i64)> {
    usage
        .iter()
        .map(|(key, stat)| (key.clone(), (stat.count, stat.last_used_ms)))
        .collect()
}

/// The usage to write: the frecency's entries, each keeping the fields this client does not
/// know of the entry it replaces.
fn usage_stats(
    frecency: &Frecency,
    base: &BTreeMap<String, UsageStat>,
) -> BTreeMap<String, UsageStat> {
    frecency
        .entries()
        .iter()
        .map(|(key, &(count, last_used_ms))| {
            let unknown = base
                .get(key)
                .map(|stat| stat.unknown.clone())
                .unwrap_or_default();
            (
                key.clone(),
                UsageStat {
                    count,
                    last_used_ms,
                    unknown,
                },
            )
        })
        .collect()
}

fn gif_ref(entry: &FavoriteGifEntry) -> GifRef {
    let media = entry.media.values().next();
    GifRef {
        url: entry.url.clone(),
        src: media.map(|m| m.src.clone()).unwrap_or_default(),
        proxy_src: entry.proxy_url.clone(),
        width: entry.width,
        height: entry.height,
    }
}

/// A new favourite as the original stores one (`syncedEntry`): the page URL, the proxied
/// media as `proxy_url` (the URL itself without one), the size.
fn favorite_entry(gif: &GifRef) -> FavoriteGifEntry {
    FavoriteGifEntry {
        url: gif.url.clone(),
        proxy_url: if gif.proxy_src.is_empty() {
            gif.url.clone()
        } else {
            gif.proxy_src.clone()
        },
        width: gif.width,
        height: gif.height,
        ..FavoriteGifEntry::default()
    }
}

/// `<:name:id>` or `<a:name:id>` at the start of `text`: its length in bytes and the id.
fn custom_emoji_at(text: &str) -> Option<(usize, Snowflake)> {
    let end = text.find('>')?;
    let inner = text.get(1..end)?;
    let inner = inner.strip_prefix('a').unwrap_or(inner);
    let (name, id) = inner.strip_prefix(':')?.split_once(':')?;
    let name_ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '~');
    let id_ok = !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit());
    if !(name_ok && id_ok) {
        return None;
    }
    Some((end + 1, Snowflake(id.parse().ok()?)))
}

/// The longest Unicode emoji of the dataset at the start of `text`: its length in bytes and
/// its name.
fn unicode_emoji_at(text: &str) -> Option<(usize, &'static str)> {
    let mut chars = text.chars();
    let first = chars.next()?;
    if first.is_ascii() {
        // Only keycaps (`1️⃣`, `#️⃣`) start with ASCII.
        let second = chars.next()?;
        if second != '\u{FE0F}' && second != '\u{20E3}' {
            return None;
        }
    }
    let ends: Vec<usize> = text
        .char_indices()
        .skip(1)
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .take(MAX_EMOJI_CHARS)
        .collect();
    ends.into_iter().rev().find_map(|end| {
        dataset()
            .by_surrogate(&text[..end])
            .map(|emoji| (end, emoji.name()))
    })
}

/// Whether the instance gives the user every guild's expressions everywhere (the
/// `feature_global_expressions` limit, which premium raises).
fn global_expressions(session: &Session, guild_features: &BTreeSet<String>) -> bool {
    session.limits.as_deref().is_some_and(|config| {
        limits::resolve(
            config,
            "feature_global_expressions",
            &session.traits(),
            guild_features,
        )
        .is_some_and(|value| value > 0.0)
    })
}

/// `checkEmojiAvailability` / `checkStickerAvailability` for an expression of the guild
/// `owner` in `channel`.
fn availability(
    session: &Session,
    guilds: &Guilds,
    me: Snowflake,
    owner: Snowflake,
    channel: Option<&Channel>,
    permission: Permissions,
) -> Usability {
    let channel_guild = channel.and_then(|channel| channel.guild_id);
    let features: BTreeSet<String> = channel_guild
        .and_then(|guild| guilds.by_id.get(&guild))
        .map(|record| record.guild.features.iter().cloned().collect())
        .unwrap_or_default();
    let global = global_expressions(session, &features);
    let Some(channel_guild) = channel_guild else {
        return if global {
            Usability::Yes
        } else {
            Usability::NeedsPremium
        };
    };
    if owner == channel_guild {
        return Usability::Yes;
    }
    let allowed =
        channel.is_some_and(|channel| guilds.permissions_in(me, channel).contains(permission));
    if !allowed {
        Usability::NeedsPermission
    } else if global {
        Usability::Yes
    } else {
        Usability::NeedsPremium
    }
}

// --- Selectors -------------------------------------------------------------------------------

/// Whether the user may use `emoji` in `channel` (`None`: outside any channel, as a DM).
#[must_use]
pub fn usable(app: &App, emoji: &EmojiRef, channel: Option<Snowflake>) -> Usability {
    let EmojiRef::Custom { id, .. } = emoji else {
        return Usability::Yes;
    };
    let Some(me) = app.session.user() else {
        return Usability::NeedsPermission;
    };
    // An emoji of a guild the user is not in is external everywhere.
    let owner = app
        .chat
        .expressions
        .emoji_guild(*id)
        .or_else(|| {
            app.guilds.by_id.iter().find_map(|(guild_id, record)| {
                record
                    .guild
                    .emojis
                    .iter()
                    .any(|known| known.id == *id)
                    .then_some(*guild_id)
            })
        })
        .unwrap_or(Snowflake(0));
    availability(
        &app.session,
        &app.guilds,
        me.id,
        owner,
        channel.and_then(|channel| app.channels.by_id.get(&channel)),
        Permissions::USE_EXTERNAL_EMOJIS,
    )
}

/// What the emoji picker is opened for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PickerFilter {
    /// The channel the emoji would be used in (usability); `None` outside any channel.
    pub channel_id: Option<Snowflake>,
}

/// The icon of a section in the picker's category rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionIcon {
    /// A star.
    Favorites,
    /// A clock.
    FrequentlyUsed,
    /// The guild's icon.
    Guild(Snowflake),
    /// The category's icon ([`Category::icon_name`]).
    Category(Category),
    /// Search results (no rail entry).
    Search,
}

/// One emoji of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiCell {
    /// With the skin tone applied.
    pub emoji: EmojiRef,
    /// Its names, for the inspector and the tooltip.
    pub names: Vec<String>,
    /// Shown but not usable. The picker hides what the user cannot use (it counts them in
    /// [`EmojiPickerModel::locked_count`]), so its sections hold only `false`.
    pub locked: bool,
}

/// One section of the emoji picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiSection {
    /// `favorites`, `frequently-used`, the guild id, the category key, or `search`.
    pub id: String,
    pub label: String,
    pub icon: SectionIcon,
    pub items: Vec<EmojiCell>,
    /// Folded: the header shows, the cells do not (`EmojiPicker.isCategoryCollapsed`, #414).
    pub collapsed: bool,
}

/// The emoji picker (Text chat spec §3.4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmojiPickerModel {
    pub sections: Vec<EmojiSection>,
    /// Custom emoji hidden because the user cannot use them here (the upsell banner).
    pub locked_count: usize,
    /// The guilds of those emoji, in picker order.
    pub locked_guilds: Vec<Snowflake>,
}

/// An emoji of the picker's flat list (`buildAllEmojis`).
struct Candidate {
    emoji: EmojiRef,
    names: Vec<String>,
    keywords: Vec<String>,
    key: String,
    /// The guild of a custom emoji.
    guild: Option<Snowflake>,
    category: Option<Category>,
}

/// The channel's guild first, then the other guilds in rail order.
fn guilds_in_picker_order(app: &App, channel_guild: Option<Snowflake>) -> Vec<Snowflake> {
    let mut order: Vec<Snowflake> = channel_guild.into_iter().collect();
    order.extend(
        crate::selectors::guild_order(app)
            .into_iter()
            .filter(|guild| Some(*guild) != channel_guild),
    );
    order
}

/// Every emoji in the original's order: Unicode, then the custom emoji of the channel's
/// guild, then those of the other guilds in rail order, newest first within a guild.
fn candidates(app: &App, channel_guild: Option<Snowflake>) -> Vec<Candidate> {
    let expressions = &app.chat.expressions;
    let tone = expressions.skin_tone;
    let mut out: Vec<Candidate> = dataset()
        .all()
        .iter()
        .map(|emoji| Candidate {
            emoji: EmojiRef::Unicode(emoji.with_skin(tone).into_owned()),
            names: emoji.names().to_vec(),
            keywords: emoji.keywords().to_vec(),
            key: format!("{UNICODE_PREFIX}{}", emoji.name()),
            guild: None,
            category: Some(emoji.category()),
        })
        .collect();
    for guild in guilds_in_picker_order(app, channel_guild) {
        let Some(emojis) = expressions.guild_emojis.get(&guild) else {
            continue;
        };
        let mut emojis: Vec<&GuildEmoji> = emojis.iter().collect();
        emojis.sort_by_key(|emoji| std::cmp::Reverse(emoji.id));
        out.extend(emojis.into_iter().map(|emoji| Candidate {
            emoji: EmojiRef::Custom {
                id: emoji.id,
                name: emoji.name.clone(),
                animated: emoji.animated,
            },
            names: vec![emoji.name.clone()],
            keywords: Vec::new(),
            key: format!("{CUSTOM_PREFIX}{}:{}", guild.0, emoji.id.0),
            guild: Some(guild),
            category: None,
        }));
    }
    out
}

fn cell(candidate: &Candidate) -> EmojiCell {
    EmojiCell {
        emoji: candidate.emoji.clone(),
        names: candidate.names.clone(),
        locked: false,
    }
}

fn guild_name(app: &App, guild: Snowflake) -> String {
    app.guilds
        .by_id
        .get(&guild)
        .map(|record| record.guild.name.clone())
        .unwrap_or_default()
}

/// The emoji picker for `query` (empty: every section; otherwise one section of results,
/// ranked as the original: match tier, then frecency, then name). Emoji the user cannot use
/// are left out and counted in `locked_count`.
#[must_use]
pub fn emoji_picker(app: &App, query: &str, filter: &PickerFilter) -> EmojiPickerModel {
    let expressions = &app.chat.expressions;
    let channel_guild = filter
        .channel_id
        .and_then(|channel| app.channels.by_id.get(&channel))
        .and_then(|channel| channel.guild_id);
    let all = candidates(app, channel_guild);
    let mut model = EmojiPickerModel::default();
    let mut accessible: Vec<&Candidate> = Vec::with_capacity(all.len());
    for candidate in &all {
        if usable(app, &candidate.emoji, filter.channel_id) == Usability::Yes {
            accessible.push(candidate);
        } else {
            model.locked_count += 1;
            if let Some(guild) = candidate.guild
                && !model.locked_guilds.contains(&guild)
            {
                model.locked_guilds.push(guild);
            }
        }
    }
    let now = expressions.now_with(app.channels.by_id.values());

    let query = normalize_query(query);
    if !query.is_empty() {
        let mut matches: Vec<(MatchTier, f64, usize)> = Vec::new();
        for (order, candidate) in accessible.iter().enumerate() {
            let names: Vec<&str> = candidate.names.iter().map(String::as_str).collect();
            let keywords: Vec<&str> = candidate.keywords.iter().map(String::as_str).collect();
            if let Some(tier) = match_tier(&names, &keywords, &query) {
                matches.push((tier, expressions.frecency.score(&candidate.key, now), order));
            }
        }
        matches.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.1.total_cmp(&a.1))
                .then_with(|| compare_names(&accessible[a.2].names[0], &accessible[b.2].names[0]))
                .then_with(|| a.2.cmp(&b.2))
        });
        model.sections.push(EmojiSection {
            id: "search".to_owned(),
            label: "Search results".to_owned(),
            icon: SectionIcon::Search,
            items: matches
                .into_iter()
                .map(|(_, _, order)| cell(accessible[order]))
                .collect(),
            collapsed: false,
        });
        return model;
    }

    // Favourites in picker order (`getFavoriteEmojis`), then the 42 most used.
    let favorites: HashSet<&str> = expressions
        .favorite_emojis
        .iter()
        .map(String::as_str)
        .collect();
    let favorite_cells: Vec<EmojiCell> = accessible
        .iter()
        .filter(|candidate| favorites.contains(candidate.key.as_str()))
        .map(|candidate| cell(candidate))
        .collect();
    if !favorite_cells.is_empty() {
        model.sections.push(EmojiSection {
            id: "favorites".to_owned(),
            label: "Favorited".to_owned(),
            icon: SectionIcon::Favorites,
            items: favorite_cells,
            collapsed: false,
        });
    }
    let by_key: HashMap<&str, &Candidate> = accessible
        .iter()
        .map(|candidate| (candidate.key.as_str(), *candidate))
        .collect();
    let frequent: Vec<EmojiCell> = expressions
        .frecency
        .top(usize::MAX, now)
        .into_iter()
        .filter_map(|key| by_key.get(key))
        .take(MAX_FRECENT_EMOJIS)
        .map(|candidate| cell(candidate))
        .collect();
    if !frequent.is_empty() {
        model.sections.push(EmojiSection {
            id: "frequently-used".to_owned(),
            label: "Frequently used".to_owned(),
            icon: SectionIcon::FrequentlyUsed,
            items: frequent,
            collapsed: false,
        });
    }
    for candidate in &accessible {
        let Some(guild) = candidate.guild else {
            continue;
        };
        match model.sections.last_mut() {
            Some(section) if section.icon == SectionIcon::Guild(guild) => {
                section.items.push(cell(candidate));
            }
            _ => model.sections.push(EmojiSection {
                id: guild.0.to_string(),
                label: guild_name(app, guild),
                icon: SectionIcon::Guild(guild),
                items: vec![cell(candidate)],
                collapsed: false,
            }),
        }
    }
    for category in Category::ALL {
        let items: Vec<EmojiCell> = accessible
            .iter()
            .filter(|candidate| candidate.category == Some(category))
            .map(|candidate| cell(candidate))
            .collect();
        if !items.is_empty() {
            model.sections.push(EmojiSection {
                id: category.key().to_owned(),
                label: category.label().to_owned(),
                icon: SectionIcon::Category(category),
                items,
                collapsed: false,
            });
        }
    }
    // Folded sections show their header alone (#414).
    for section in &mut model.sections {
        section.collapsed = expressions.collapsed_emoji_sections.contains(&section.id);
    }
    model
}

/// One guild's stickers in the sticker picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickerSection {
    pub guild_id: Snowflake,
    /// The guild's name.
    pub label: String,
    pub stickers: Vec<GuildSticker>,
    /// Folded: the header shows, the stickers do not (`StickerPicker.isCategoryCollapsed`,
    /// #414).
    pub collapsed: bool,
}

/// Folds the section `id` of `collapsed`, or unfolds it (`toggleCategory`); `false` when
/// nothing changed (`MAX_COLLAPSED_CATEGORIES` reached, or the search "section").
fn toggle_section(collapsed: &mut Vec<String>, id: &str) -> bool {
    if let Some(index) = collapsed.iter().position(|known| known == id) {
        collapsed.remove(index);
        true
    } else if id == "search" || collapsed.len() >= MAX_COLLAPSED_SECTIONS {
        false
    } else {
        collapsed.push(id.to_owned());
        true
    }
}

/// The id of the sticker picker's "Frequently used" section (`buildPickerRows`' category).
pub const FREQUENT_STICKERS_SECTION: &str = "frequently-used";

/// The id a guild's section of the sticker picker folds by: the guild's id.
#[must_use]
pub fn sticker_section_id(guild_id: Snowflake) -> String {
    guild_id.to_string()
}

/// The sticker picker: the frequently used stickers, then each guild's (the channel's guild
/// first, then rail order); only those usable in the channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StickerPickerModel {
    pub frequently_used: Vec<GuildSticker>,
    /// "Frequently used" is folded (#414).
    pub frequently_used_collapsed: bool,
    pub sections: Vec<StickerSection>,
    /// Stickers hidden because the user cannot use them here.
    pub locked_count: usize,
}

/// The sticker picker for a channel.
#[must_use]
pub fn sticker_picker(app: &App, channel: Option<Snowflake>) -> StickerPickerModel {
    let expressions = &app.chat.expressions;
    let Some(me) = app.session.user() else {
        return StickerPickerModel::default();
    };
    let channel_record = channel.and_then(|channel| app.channels.by_id.get(&channel));
    let channel_guild = channel_record.and_then(|channel| channel.guild_id);
    let mut model = StickerPickerModel::default();
    let mut usable_by_key: HashMap<String, &GuildSticker> = HashMap::new();
    for guild in guilds_in_picker_order(app, channel_guild) {
        let Some(stickers) = expressions.guild_stickers.get(&guild) else {
            continue;
        };
        let usability = availability(
            &app.session,
            &app.guilds,
            me.id,
            guild,
            channel_record,
            Permissions::USE_EXTERNAL_STICKERS,
        );
        if usability != Usability::Yes {
            model.locked_count += stickers.len();
            continue;
        }
        for sticker in stickers {
            usable_by_key.insert(format!("{}:{}", guild.0, sticker.id.0), sticker);
        }
        if !stickers.is_empty() {
            model.sections.push(StickerSection {
                guild_id: guild,
                label: guild_name(app, guild),
                stickers: stickers.clone(),
                collapsed: expressions
                    .collapsed_sticker_sections
                    .contains(&sticker_section_id(guild)),
            });
        }
    }
    let now = expressions.now_with(app.channels.by_id.values());
    model.frequently_used = expressions
        .sticker_frecency
        .top(usize::MAX, now)
        .into_iter()
        .filter_map(|key| usable_by_key.get(key).map(|sticker| (*sticker).clone()))
        .take(MAX_FRECENT_EMOJIS)
        .collect();
    model.frequently_used_collapsed = expressions
        .collapsed_sticker_sections
        .iter()
        .any(|id| id == FREQUENT_STICKERS_SECTION);
    model
}

/// The saved media picker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MemePickerModel {
    /// The most used first, then as the server listed them (newest first).
    pub memes: Vec<FavoriteMeme>,
}

/// The saved media picker.
#[must_use]
pub fn meme_picker(app: &App) -> MemePickerModel {
    let expressions = &app.chat.expressions;
    let now = expressions.now_with(app.channels.by_id.values());
    let score = |meme: &FavoriteMeme| expressions.meme_frecency.score(&meme.id.0.to_string(), now);
    let mut memes: Vec<(usize, &FavoriteMeme)> = expressions.memes.iter().enumerate().collect();
    memes.sort_by(|(a_order, a), (b_order, b)| {
        score(b)
            .total_cmp(&score(a))
            .then_with(|| a_order.cmp(b_order))
    });
    MemePickerModel {
        memes: memes.into_iter().map(|(_, meme)| meme.clone()).collect(),
    }
}

/// The GIF picker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GifPickerModel {
    pub view: GifView,
    /// The search text.
    pub query: String,
    /// The GIFs of the view: the search's (or the category's), the trending ones, or (the
    /// default view without a search) the featured ones.
    pub results: Vec<Gif>,
    /// The default view's category tiles.
    pub categories: Vec<GifCategory>,
    pub favorites: Vec<GifRef>,
    pub suggestions: Vec<String>,
    /// Show the skeleton grid.
    pub loading_skeleton: bool,
    /// The provider's display name ("Klipy"), from the discovery document.
    pub provider_name: Option<String>,
}

/// The GIF picker as the store has it.
#[must_use]
pub fn gif_picker(app: &App) -> GifPickerModel {
    let gifs = &app.chat.expressions.gifs;
    let searching = !gifs.query.trim().is_empty();
    let results = match (&gifs.view, searching) {
        (GifView::Category(_), _) | (_, true) => gifs.results.clone(),
        (GifView::Trending, false) => gifs.trending.clone(),
        (GifView::Default, false) => gifs
            .featured
            .as_ref()
            .map(|featured| featured.gifs.clone())
            .unwrap_or_default(),
        (GifView::Favorites, false) => Vec::new(),
    };
    GifPickerModel {
        view: gifs.view.clone(),
        query: gifs.query.clone(),
        results,
        categories: gifs
            .featured
            .as_ref()
            .map(|featured| featured.categories.clone())
            .unwrap_or_default(),
        favorites: gifs.favorites.clone(),
        suggestions: gifs.suggestions.clone(),
        loading_skeleton: gifs.loading_skeleton,
        provider_name: app
            .session
            .gif
            .as_ref()
            .map(|gif| gif.display_name.clone())
            .filter(|name| !name.is_empty()),
    }
}

/// The attachment a saved media item will be once sent, for its pending row: its file, name,
/// size and picture size (`UploadingAttachment.fromDescriptor` of
/// `useTextareaExpressionHandlers.ts`, #374).
fn meme_attachment(meme: &FavoriteMeme) -> Attachment {
    Attachment {
        id: meme.attachment_id,
        filename: meme.filename.clone(),
        title: Some(meme.name.clone()).filter(|name| !name.is_empty()),
        description: meme.alt_text.clone(),
        content_type: Some(meme.content_type.clone()).filter(|kind| !kind.is_empty()),
        size: meme.size,
        url: meme.url.clone(),
        proxy_url: String::new(),
        width: meme.width,
        height: meme.height,
        placeholder: None,
        flags: 0,
        nsfw: false,
        duration: meme.duration,
        waveform: None,
        expires_at: None,
        expired: false,
        content_hash: meme.content_hash.clone(),
    }
}
