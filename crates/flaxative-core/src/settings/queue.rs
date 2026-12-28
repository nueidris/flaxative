//! The settings write queue (Settings spec §5.3).
//!
//! `PATCH /users/@me/settings` is limited to 20 requests per 10 seconds
//! (`api/rate_limit_configs/UserRateLimitConfig.ts:119-122`). The queue keeps under it for
//! any input:
//!
//! - A change is applied to [`SettingsQueue::settings`] at once and queued. The queue holds
//!   one pending batch; later changes merge into it member by member.
//! - One request is in flight at a time. The pending batch goes out when the previous answer
//!   is in and [`SPACING`] has passed since the previous send (a timer: the store has no
//!   clock), so at most two requests leave per second.
//! - The server's copy is replaced by every answer, `USER_SETTINGS_UPDATE` and `READY`; what
//!   is shown is that copy with the writes on their way laid over it, so a member with a
//!   change on its way keeps the change and every other member follows the server.
//! - A refusal drops its batch: the members it carried show the server's copy again, the
//!   later changes stay, and the server's message is the toast.
//! - The synced preferences' members ([`PrefsChange`]) travel in the same batch, as one
//!   `synced_preferences` member built when the batch is sent, from the newest snapshot the
//!   server gave, with that snapshot's bytes ([`PrefsBase`]) for the runtime to hash into
//!   `synced_preferences_base_hash`. A `SYNCED_PREFERENCES_CONFLICT` refusal fetches the
//!   settings and sends the batch again on the newest snapshot, at most
//!   [`MAX_CONFLICT_RETRIES`] times (`UserSettings.ts:179,1139-1180`). A snapshot that does
//!   not decode means no synced write at all: those changes wait for a readable one.
//!
//! - The pickers' members ([`PickerParts`]: emoji, sticker and saved-media use, favourite
//!   emoji, skin tone, favourite GIFs, soundboard favourites) are written by the text chat's
//!   expressions through the same batch (#1212), each part whole, so there is one writer of
//!   the snapshot and one base. Each such write has a ticket; how it ended (taken, or
//!   refused for good) is [`SettingsQueue::take_picker_outcomes`], for the expressions to
//!   keep or roll back their change.
//! - A change of a synced shortcut ([`KeybindEdit`]) names one record of the account's list.
//!   It is made on the newest snapshot; when that no longer has the record, it is dropped.
//!
//! Requests: [`ApiRequest::WriteUserSettings`] (answered by
//! [`ApiResult::UserSettingsWritten`] with the same `seq`) and
//! [`ApiRequest::FetchUserSettings`] ([`ApiResult::UserSettingsFetched`]). The older
//! writers (`PatchUserSettings`: presence, links, chat settings) are not moved here; their
//! answers are taken as snapshots like any other. None of them writes the synced
//! preferences: the queue is their only writer (#1212; the chat settings' `sanitize_urls`
//! is [`PrefsChange::SanitizeUrls`]), and `tests/synced_prefs_one_writer.rs` keeps it so.
//! The empty snapshot is sent as `null`, as the original does.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::prefs::{
    ChannelTypingMode, DmMessagePreviewMode, FavoriteCategoryCollapse, FavoriteCategoryEdit,
    FavoriteChannelCategoryEdit, FavoriteChannelEdit, FavoriteChannelReorderEdit,
    FavoriteGifEntry, FavoritesState, KeybindEdit, SyncedPreferences, UsageStat,
};
use fluxer_proto::{GatewayEvent, UserSettings};

use super::SettingsAction;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::{EffectId, TimerId};

/// The least time between two sends.
pub const SPACING: Duration = Duration::from_millis(500);
/// How many times a conflicting synced write is rebuilt and sent again
/// (`MAX_SYNCED_PREFERENCES_CONFLICT_RETRIES`, `UserSettings.ts:179`).
pub const MAX_CONFLICT_RETRIES: u8 = 3;
/// The refusal of a synced write built on a snapshot that is no longer the server's
/// (`UserAccountSettingsService.ts:295-303`).
pub const SYNCED_PREFERENCES_CONFLICT: &str = "SYNCED_PREFERENCES_CONFLICT";

/// The decoded bytes of the synced-preferences snapshot a write was built on. The runtime
/// sends their lowercase hex SHA-256 as `synced_preferences_base_hash` (an empty snapshot
/// hashes as zero bytes). `Debug` prints the length only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PrefsBase(pub Vec<u8>);

impl fmt::Debug for PrefsBase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PrefsBase({} bytes)", self.0.len())
    }
}

/// A member of the synced preferences this client writes: the owned members of the
/// `accessibility` block (spec §5.2) and of the `privacy` block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrefsMember {
    SaturationFactor,
    AlwaysUnderlineLinks,
    ShowTextareaFocusRing,
    HideKeyboardHints,
    MessageGroupSpacing,
    FontSize,
    ShowUserAvatarsInCompactMode,
    ChannelTypingIndicatorMode,
    VoiceChannelJoinRequiresDoubleClick,
    ShowFavorites,
    DmMessagePreviewMode,
    ShowFadedUnreadOnMutedChannels,
    ConfirmBeforeStartingCalls,
    StayInteractiveWhenUnfocused,
    ConfirmBeforeJoiningVoiceChannels,
    CompactMessageGroupSpacing,
    DimStrikethroughText,
    SequentialFileSend,
    AnimateGifPicker,
    DisableStreamPreviews,
    ShowActiveNow,
    PreuploadMessageAttachments,
    /// `sanitize_urls` (field 82), "Remove tracking parameters from links" (#1212).
    SanitizeUrls,
    /// `accessibility.enable_tts_command` (49), "Enable /tts speech playback" (read aloud).
    EnableTtsCommand,
    /// `accessibility.tts_rate` (50), "Speech playback speed" (read aloud).
    TtsRate,
}

/// A change of one synced-preferences member, as written. The values are taken as given:
/// the original's clamping (font size, spacings) is the rules' (Task 10).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PrefsChange {
    SaturationFactor(f64),
    AlwaysUnderlineLinks(bool),
    ShowTextareaFocusRing(bool),
    HideKeyboardHints(bool),
    MessageGroupSpacing(f64),
    FontSize(f64),
    ShowUserAvatarsInCompactMode(bool),
    ChannelTypingIndicatorMode(ChannelTypingMode),
    VoiceChannelJoinRequiresDoubleClick(bool),
    ShowFavorites(bool),
    DmMessagePreviewMode(DmMessagePreviewMode),
    ShowFadedUnreadOnMutedChannels(bool),
    ConfirmBeforeStartingCalls(bool),
    StayInteractiveWhenUnfocused(bool),
    ConfirmBeforeJoiningVoiceChannels(bool),
    CompactMessageGroupSpacing(f64),
    DimStrikethroughText(bool),
    SequentialFileSend(bool),
    AnimateGifPicker(bool),
    DisableStreamPreviews(bool),
    /// Written as the original does: left out at its default.
    ShowActiveNow(bool),
    /// Written as the original does: left out at the account's default, `default_on`.
    PreuploadMessageAttachments {
        value: bool,
        default_on: bool,
    },
    /// `sanitize_urls`, written by the chat settings (#1212).
    SanitizeUrls(bool),
    /// `enable_tts_command` (read aloud).
    EnableTtsCommand(bool),
    /// `tts_rate` (read aloud), one of the presets.
    TtsRate(f64),
}

impl PrefsChange {
    /// The member it changes.
    #[must_use]
    pub const fn member(&self) -> PrefsMember {
        match self {
            Self::SaturationFactor(_) => PrefsMember::SaturationFactor,
            Self::AlwaysUnderlineLinks(_) => PrefsMember::AlwaysUnderlineLinks,
            Self::ShowTextareaFocusRing(_) => PrefsMember::ShowTextareaFocusRing,
            Self::HideKeyboardHints(_) => PrefsMember::HideKeyboardHints,
            Self::MessageGroupSpacing(_) => PrefsMember::MessageGroupSpacing,
            Self::FontSize(_) => PrefsMember::FontSize,
            Self::ShowUserAvatarsInCompactMode(_) => PrefsMember::ShowUserAvatarsInCompactMode,
            Self::ChannelTypingIndicatorMode(_) => PrefsMember::ChannelTypingIndicatorMode,
            Self::VoiceChannelJoinRequiresDoubleClick(_) => {
                PrefsMember::VoiceChannelJoinRequiresDoubleClick
            }
            Self::ShowFavorites(_) => PrefsMember::ShowFavorites,
            Self::DmMessagePreviewMode(_) => PrefsMember::DmMessagePreviewMode,
            Self::ShowFadedUnreadOnMutedChannels(_) => PrefsMember::ShowFadedUnreadOnMutedChannels,
            Self::ConfirmBeforeStartingCalls(_) => PrefsMember::ConfirmBeforeStartingCalls,
            Self::StayInteractiveWhenUnfocused(_) => PrefsMember::StayInteractiveWhenUnfocused,
            Self::ConfirmBeforeJoiningVoiceChannels(_) => {
                PrefsMember::ConfirmBeforeJoiningVoiceChannels
            }
            Self::CompactMessageGroupSpacing(_) => PrefsMember::CompactMessageGroupSpacing,
            Self::DimStrikethroughText(_) => PrefsMember::DimStrikethroughText,
            Self::SequentialFileSend(_) => PrefsMember::SequentialFileSend,
            Self::AnimateGifPicker(_) => PrefsMember::AnimateGifPicker,
            Self::DisableStreamPreviews(_) => PrefsMember::DisableStreamPreviews,
            Self::ShowActiveNow(_) => PrefsMember::ShowActiveNow,
            Self::PreuploadMessageAttachments { .. } => PrefsMember::PreuploadMessageAttachments,
            Self::SanitizeUrls(_) => PrefsMember::SanitizeUrls,
            Self::EnableTtsCommand(_) => PrefsMember::EnableTtsCommand,
            Self::TtsRate(_) => PrefsMember::TtsRate,
        }
    }

    /// Writes the change into a snapshot; every other member stays as it is.
    pub fn apply_to(&self, prefs: &mut SyncedPreferences) {
        let a = &mut prefs.accessibility;
        match *self {
            Self::SaturationFactor(v) => a.saturation_factor = Some(v),
            Self::AlwaysUnderlineLinks(v) => a.always_underline_links = v,
            Self::ShowTextareaFocusRing(v) => a.show_textarea_focus_ring = Some(v),
            Self::HideKeyboardHints(v) => a.hide_keyboard_hints = v,
            Self::MessageGroupSpacing(v) => a.message_group_spacing = Some(v),
            Self::FontSize(v) => a.font_size = Some(v),
            Self::ShowUserAvatarsInCompactMode(v) => a.show_user_avatars_in_compact_mode = Some(v),
            Self::ChannelTypingIndicatorMode(v) => a.channel_typing_indicator_mode = v.into(),
            Self::VoiceChannelJoinRequiresDoubleClick(v) => {
                a.voice_channel_join_requires_double_click = Some(v);
            }
            Self::ShowFavorites(v) => a.show_favorites = Some(v),
            Self::DmMessagePreviewMode(v) => a.dm_message_preview_mode = v,
            Self::ShowFadedUnreadOnMutedChannels(v) => {
                a.show_faded_unread_on_muted_channels = Some(v);
            }
            Self::ConfirmBeforeStartingCalls(v) => a.confirm_before_starting_calls = Some(v),
            Self::StayInteractiveWhenUnfocused(v) => a.stay_interactive_when_unfocused = Some(v),
            Self::ConfirmBeforeJoiningVoiceChannels(v) => {
                a.confirm_before_joining_voice_channels = Some(v);
            }
            Self::CompactMessageGroupSpacing(v) => a.compact_message_group_spacing = Some(v),
            Self::DimStrikethroughText(v) => a.dim_strikethrough_text = Some(v),
            Self::SequentialFileSend(v) => a.sequential_file_send = Some(v),
            Self::AnimateGifPicker(v) => a.animate_gif_picker = Some(v),
            Self::DisableStreamPreviews(v) => prefs.privacy.disable_stream_previews = v,
            Self::ShowActiveNow(v) => prefs.privacy.set_show_active_now(v),
            Self::PreuploadMessageAttachments { value, default_on } => prefs
                .privacy
                .set_preupload_message_attachments(value, default_on),
            Self::SanitizeUrls(v) => prefs.sanitize_urls = v,
            Self::EnableTtsCommand(v) => a.enable_tts_command = Some(v),
            Self::TtsRate(v) => a.tts_rate = Some(v),
        }
    }
}

/// The pickers' parts of the synced preferences a write of the text chat's expressions
/// changes (#1212), each whole; `None` leaves a part as the snapshot has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickerParts {
    /// `emoji_picker.usage`.
    pub emoji_usage: Option<BTreeMap<String, UsageStat>>,
    /// `emoji_picker.favorite_emoji_ids`.
    pub favorite_emoji_ids: Option<Vec<String>>,
    /// `emoji_picker.collapsed_category_ids` (#414).
    pub emoji_collapsed: Option<Vec<String>>,
    /// `sticker_picker.usage`.
    pub sticker_usage: Option<BTreeMap<String, UsageStat>>,
    /// `sticker_picker.collapsed_category_ids` (#414).
    pub sticker_collapsed: Option<Vec<String>>,
    /// `memes_picker.usage`.
    pub meme_usage: Option<BTreeMap<String, UsageStat>>,
    /// `emoji.skin_tone`.
    pub skin_tone: Option<String>,
    /// `favorite_gifs.entries`.
    pub favorite_gifs: Option<Vec<FavoriteGifEntry>>,
    /// `soundboard_picker.favorite_sound_keys`.
    pub soundboard_favorites: Option<Vec<String>>,
}

impl PickerParts {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Takes `later` in: each part it sets replaces this one's.
    fn merge(&mut self, later: &Self) {
        fn take<T: Clone>(part: &mut Option<T>, later: &Option<T>) {
            if later.is_some() {
                part.clone_from(later);
            }
        }
        take(&mut self.emoji_usage, &later.emoji_usage);
        take(&mut self.favorite_emoji_ids, &later.favorite_emoji_ids);
        take(&mut self.emoji_collapsed, &later.emoji_collapsed);
        take(&mut self.sticker_usage, &later.sticker_usage);
        take(&mut self.sticker_collapsed, &later.sticker_collapsed);
        take(&mut self.meme_usage, &later.meme_usage);
        take(&mut self.skin_tone, &later.skin_tone);
        take(&mut self.favorite_gifs, &later.favorite_gifs);
        take(&mut self.soundboard_favorites, &later.soundboard_favorites);
    }

    /// Writes the parts into a snapshot; everything else stays as it is.
    pub fn apply_to(&self, prefs: &mut SyncedPreferences) {
        if let Some(usage) = &self.emoji_usage {
            prefs.emoji_picker.usage.clone_from(usage);
        }
        if let Some(ids) = &self.favorite_emoji_ids {
            prefs.emoji_picker.favorite_emoji_ids.clone_from(ids);
        }
        if let Some(ids) = &self.emoji_collapsed {
            prefs.emoji_picker.collapsed_category_ids.clone_from(ids);
        }
        if let Some(usage) = &self.sticker_usage {
            prefs.sticker_picker.usage.clone_from(usage);
        }
        if let Some(ids) = &self.sticker_collapsed {
            prefs.sticker_picker.collapsed_category_ids.clone_from(ids);
        }
        if let Some(usage) = &self.meme_usage {
            prefs.memes_picker.usage.clone_from(usage);
        }
        if let Some(tone) = &self.skin_tone {
            prefs.skin_tone.clone_from(tone);
        }
        if let Some(entries) = &self.favorite_gifs {
            prefs.favorite_gifs.entries.clone_from(entries);
        }
        if let Some(keys) = &self.soundboard_favorites {
            prefs.soundboard_favorites.clone_from(keys);
        }
    }
}

/// How a picker write ([`SettingsQueue::change_picker`]) ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickerOutcome {
    /// The ticket it was queued with.
    pub ticket: u64,
    /// The server took it; `false`: refused for good (the account keeps what it had).
    pub accepted: bool,
}

/// Ordered operations on field 40. Membership and category edits must replay in the
/// order they happened, including when a conflict fetch supplies a newer snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
enum FavoriteEdit {
    Membership(FavoriteChannelEdit),
    Category(FavoriteCategoryEdit),
    Collapse(FavoriteCategoryCollapse),
    Move(FavoriteChannelCategoryEdit),
    ReorderChannel(FavoriteChannelReorderEdit),
    HideMutedChannels(bool),
}

impl FavoriteEdit {
    fn apply(&self, favorites: &mut FavoritesState) -> bool {
        match self {
            Self::Membership(edit) => favorites.apply_channel(edit),
            Self::Category(edit) => favorites.apply_category(edit),
            Self::Collapse(edit) => favorites.apply_category_collapse(edit),
            Self::Move(edit) => favorites.apply_channel_category(edit),
            Self::ReorderChannel(edit) => favorites.reorder_channel(edit),
            Self::HideMutedChannels(hide) => {
                let changed = favorites.hide_muted_channels != *hide;
                favorites.hide_muted_channels = *hide;
                changed
            }
        }
    }
}

/// Changes not sent yet, or on their way: the members of a patch and the synced members.
#[derive(Clone, Debug, Default, PartialEq)]
struct Batch {
    patch: UserSettingsPatch,
    /// At most one change per member, in the order they were made.
    prefs: Vec<PrefsChange>,
    /// The pickers' parts (#1212).
    picker: PickerParts,
    /// The tickets of the picker writes this batch carries.
    tickets: Vec<u64>,
    /// At most one change per synced shortcut.
    keybinds: Vec<KeybindEdit>,
    /// Ordered account-scoped Favorite changes, never a full stale snapshot.
    favorite_edits: Vec<FavoriteEdit>,
}

impl Batch {
    fn is_empty(&self) -> bool {
        self.patch == UserSettingsPatch::default() && !self.writes_prefs()
    }

    /// Whether the batch writes the synced preferences.
    fn writes_prefs(&self) -> bool {
        !self.prefs.is_empty() || !self.picker.is_empty() || !self.keybinds.is_empty() || !self.favorite_edits.is_empty()
    }

    /// Takes `later` in: its members replace this batch's, member by member.
    fn merge(&mut self, later: &Self) {
        self.patch = merged(&self.patch, &later.patch);
        for change in &later.prefs {
            self.push_pref(*change);
        }
        self.picker.merge(&later.picker);
        self.tickets.extend_from_slice(&later.tickets);
        for edit in &later.keybinds {
            self.push_keybind(edit);
        }
        self.favorite_edits.extend_from_slice(&later.favorite_edits);
    }

    /// Writes the synced members into a snapshot.
    fn apply_prefs(&self, prefs: &mut SyncedPreferences) {
        self.picker.apply_to(prefs);
        for change in &self.prefs {
            change.apply_to(prefs);
        }
        for edit in &self.keybinds {
            prefs.keybinds.apply(edit);
        }
        for edit in &self.favorite_edits {
            edit.apply(&mut prefs.favorites);
        }
    }

    fn push_pref(&mut self, change: PrefsChange) {
        self.prefs.retain(|known| known.member() != change.member());
        self.prefs.push(change);
    }

    fn push_keybind(&mut self, edit: &KeybindEdit) {
        let Some(known) = self.keybinds.iter_mut().find(|known| known.id == edit.id) else {
            self.keybinds.push(edit.clone());
            return;
        };
        if edit.enabled.is_some() {
            known.enabled = edit.enabled;
        }
        if edit.combo.is_some() {
            known.combo.clone_from(&edit.combo);
        }
    }
}

/// `earlier` with every member `later` sets replaced by `later`'s.
fn merged(earlier: &UserSettingsPatch, later: &UserSettingsPatch) -> UserSettingsPatch {
    let (Ok(serde_json::Value::Object(mut members)), Ok(serde_json::Value::Object(newer))) =
        (serde_json::to_value(earlier), serde_json::to_value(later))
    else {
        return later.clone();
    };
    members.extend(newer);
    serde_json::from_value(serde_json::Value::Object(members)).unwrap_or_else(|error| {
        tracing::warn!(%error, "could not merge two settings patches; keeping the later");
        later.clone()
    })
}

/// The write on its way.
#[derive(Clone, Debug, PartialEq)]
struct InFlight {
    id: EffectId,
    seq: u64,
    batch: Batch,
}

/// The account's settings as shown, and the writes on their way
/// ([`UserSettingsState::queue`](super::UserSettingsState::queue)).
#[derive(Clone, Debug, Default)]
pub struct SettingsQueue {
    /// The settings as the server last gave them.
    server: Option<UserSettings>,
    /// [`server`](Self::server) with the write on its way and the pending changes laid over.
    view: Option<UserSettings>,
    /// The synced preferences of [`view`](Self::view), decoded; `None` while unreadable.
    view_prefs: Option<SyncedPreferences>,
    /// The server's snapshot does not decode: no synced write is sent.
    prefs_unreadable: bool,
    pending: Batch,
    in_flight: Option<InFlight>,
    /// Running from the last send until [`SPACING`] has passed.
    spacing: Option<TimerId>,
    /// The fetch after a conflict.
    fetch: Option<EffectId>,
    /// Conflicts in a row.
    conflicts: u8,
    seq: u64,
    /// How the picker writes ended on this event, for the expressions.
    picker_outcomes: Vec<PickerOutcome>,
}

impl SettingsQueue {
    /// The account's settings as shown: the server's with every change not yet confirmed.
    /// `None` before `READY`.
    #[must_use]
    pub fn settings(&self) -> Option<&UserSettings> {
        self.view.as_ref()
    }

    /// The synced preferences as shown. `None` before `READY` and while the account's
    /// snapshot cannot be read.
    #[must_use]
    pub fn prefs(&self) -> Option<&SyncedPreferences> {
        self.view_prefs.as_ref()
    }

    /// The account's snapshot of the synced preferences cannot be read: nothing synced is
    /// written until a readable one arrives.
    #[must_use]
    pub fn prefs_unreadable(&self) -> bool {
        self.prefs_unreadable
    }

    /// Whether a write is on its way or waiting.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.in_flight.is_some() || self.fetch.is_some() || !self.pending.is_empty()
    }

    /// Queues a change of the account's settings members. The synced members of `patch`
    /// are not the caller's to write and are dropped.
    pub(crate) fn change(&mut self, patch: &UserSettingsPatch, effects: &mut Effects<'_>) {
        let mut patch = patch.clone();
        patch.synced_preferences = None;
        patch.synced_preferences_base_hash = None;
        self.pending.merge(&Batch {
            patch,
            ..Batch::default()
        });
        self.rebuild();
        self.pump(effects);
    }

    /// Queues changes of synced-preferences members.
    pub(crate) fn change_prefs(&mut self, changes: &[PrefsChange], effects: &mut Effects<'_>) {
        for change in changes {
            // A stale Favorites switch event can arrive after the snapshot became unreadable.
            // Do not queue an edit from a disabled/unhydrated control.
            if matches!(change, PrefsChange::ShowFavorites(_)) && self.view_prefs.is_none() {
                continue;
            }
            self.pending.push_pref(*change);
        }
        self.rebuild();
        self.pump(effects);
    }

    /// Queues a change of one synced shortcut, if it changes what is shown.
    fn change_keybind(&mut self, edit: &KeybindEdit, effects: &mut Effects<'_>) {
        let changes = self
            .view_prefs
            .as_ref()
            .is_some_and(|prefs| prefs.keybinds.clone().apply(edit));
        if changes {
            self.pending.push_keybind(edit);
            self.rebuild();
            self.pump(effects);
        }
    }

    fn change_favorite(&mut self, edit: FavoriteEdit, effects: &mut Effects<'_>) {
        let changes = self
            .view_prefs
            .as_ref()
            .is_some_and(|prefs| edit.apply(&mut prefs.favorites.clone()));
        if changes {
            self.pending.favorite_edits.push(edit);
            self.rebuild();
            self.pump(effects);
        }
    }

    /// Queues a write of the pickers' parts (#1212) under `ticket`; how it ends comes out of
    /// [`take_picker_outcomes`](Self::take_picker_outcomes).
    pub(crate) fn change_picker(
        &mut self,
        ticket: u64,
        parts: PickerParts,
        effects: &mut Effects<'_>,
    ) {
        self.pending.merge(&Batch {
            picker: parts,
            tickets: vec![ticket],
            ..Batch::default()
        });
        self.rebuild();
        self.pump(effects);
    }

    /// How the picker writes ended on the last event: taken with their answer, or refused
    /// for good (a conflict is sent again first, a rate limit waits).
    pub(crate) fn take_picker_outcomes(&mut self) -> Vec<PickerOutcome> {
        std::mem::take(&mut self.picker_outcomes)
    }

    fn settle_picker(&mut self, batch: &Batch, accepted: bool) {
        self.picker_outcomes.extend(
            batch
                .tickets
                .iter()
                .map(|&ticket| PickerOutcome { ticket, accepted }),
        );
    }

    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        toast: &mut Option<String>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::Settings(SettingsAction::Write(patch))) => {
                self.change(patch, effects);
            }
            CoreEvent::User(UserAction::Settings(SettingsAction::WritePrefs(changes))) => {
                self.change_prefs(changes, effects);
            }
            CoreEvent::User(UserAction::Settings(SettingsAction::EditFavoriteChannel(edit))) => {
                self.change_favorite(FavoriteEdit::Membership(edit.clone()), effects);
            }
            CoreEvent::User(UserAction::Settings(SettingsAction::EditFavoriteCategory(edit))) => {
                self.change_favorite(FavoriteEdit::Category(edit.clone()), effects);
            }
            CoreEvent::User(UserAction::Settings(
                SettingsAction::SetFavoriteCategoryCollapsed(edit),
            )) => {
                self.change_favorite(FavoriteEdit::Collapse(edit.clone()), effects);
            }
            CoreEvent::User(UserAction::Settings(SettingsAction::MoveFavoriteChannel(edit))) => {
                self.change_favorite(FavoriteEdit::Move(edit.clone()), effects);
            }
            CoreEvent::User(UserAction::Settings(
                SettingsAction::ReorderFavoriteChannel(edit),
            )) => {
                self.change_favorite(FavoriteEdit::ReorderChannel(edit.clone()), effects);
            }
            CoreEvent::User(UserAction::Settings(
                SettingsAction::SetFavoriteHideMutedChannels(hide),
            )) => {
                self.change_favorite(FavoriteEdit::HideMutedChannels(*hide), effects);
            }
            CoreEvent::User(UserAction::Settings(SettingsAction::EditSyncedKeybind(edit))) => {
                self.change_keybind(edit, effects);
            }
            CoreEvent::Gateway(GatewayEvent::Ready(ready)) => {
                self.take_server(&ready.user_settings);
                self.pump(effects);
            }
            CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(settings)) => {
                self.take_server(settings);
                self.pump(effects);
            }
            CoreEvent::Api(ApiResult::UserSettingsPatched { settings, .. }) => {
                self.take_server(settings);
                self.pump(effects);
            }
            CoreEvent::Api(ApiResult::UserSettingsWritten { seq, settings }) => {
                if let Some(sent) = self.in_flight.take_if(|sent| sent.seq == *seq) {
                    self.conflicts = 0;
                    self.settle_picker(&sent.batch, true);
                }
                self.take_server(settings);
                self.pump(effects);
            }
            CoreEvent::Api(ApiResult::UserSettingsFetched(settings)) => {
                self.fetch = None;
                self.take_server(settings);
                self.pump(effects);
            }
            CoreEvent::Timer(id) if self.spacing == Some(*id) => {
                self.spacing = None;
                self.pump(effects);
            }
            CoreEvent::EffectFailed { id, error } => self.on_failure(*id, error, toast, effects),
            _ => {}
        }
    }

    /// Takes the server's settings. Settings without `synced_preferences` say nothing about
    /// them: the last snapshot stays.
    fn take_server(&mut self, settings: &UserSettings) {
        let mut next = settings.clone();
        if !next.has_synced_preferences()
            && let Some(previous) = self
                .server
                .as_ref()
                .filter(|previous| previous.has_synced_preferences())
        {
            next.apply(&UserSettingsPatch {
                synced_preferences: Some(Some(
                    previous.synced_preferences().unwrap_or("").to_owned(),
                )),
                ..UserSettingsPatch::default()
            });
        }
        self.server = Some(next);
        self.rebuild();
    }

    fn on_failure(
        &mut self,
        id: EffectId,
        error: &CoreError,
        toast: &mut Option<String>,
        effects: &mut Effects<'_>,
    ) {
        if self.fetch == Some(id) {
            // The fetch after a conflict failed: the batch is still pending and goes again
            // on the snapshot known, which fails as a conflict until the retries are spent.
            self.fetch = None;
            self.pump(effects);
            return;
        }
        let Some(sent) = self.in_flight.take_if(|sent| sent.id == id) else {
            return;
        };
        let conflict = matches!(
            error,
            CoreError::Http { code: Some(code), .. } if code == SYNCED_PREFERENCES_CONFLICT
        );
        if conflict && self.conflicts < MAX_CONFLICT_RETRIES {
            self.conflicts += 1;
            self.requeue(sent.batch);
            self.fetch = Some(effects.api(ApiRequest::FetchUserSettings));
            return;
        }
        if let CoreError::RateLimited { retry_after } = error {
            // Not a refusal of the values: they go again once the server allows it.
            self.requeue(sent.batch);
            self.spacing = Some(effects.schedule((*retry_after).max(SPACING)));
            return;
        }
        // A refusal: its members show the server's copy again; later changes stay.
        self.conflicts = 0;
        self.settle_picker(&sent.batch, false);
        *toast = Some(refusal_text(error));
        self.rebuild();
        self.pump(effects);
    }

    /// Puts a batch back under the pending one: the later changes win.
    fn requeue(&mut self, mut batch: Batch) {
        batch.merge(&self.pending);
        self.pending = batch;
        self.rebuild();
    }

    /// Recomputes what is shown.
    fn rebuild(&mut self) {
        let Some(server) = &self.server else {
            self.view = None;
            self.view_prefs = None;
            return;
        };
        let layers: Vec<&Batch> = self
            .in_flight
            .iter()
            .map(|sent| &sent.batch)
            .chain(std::iter::once(&self.pending))
            .collect();
        let mut view = server.clone();
        for batch in &layers {
            view.apply(&batch.patch);
        }
        match server.synced_prefs() {
            Ok(mut prefs) => {
                self.prefs_unreadable = false;
                let mut changed = false;
                for batch in layers.iter().filter(|batch| batch.writes_prefs()) {
                    batch.apply_prefs(&mut prefs);
                    changed = true;
                }
                if changed {
                    view.apply(&UserSettingsPatch {
                        synced_preferences: Some(Some(prefs.encode())),
                        ..UserSettingsPatch::default()
                    });
                }
                self.view_prefs = Some(prefs);
            }
            Err(error) => {
                if !self.prefs_unreadable {
                    tracing::warn!(%error, "the synced preferences cannot be read; not writing them");
                }
                self.prefs_unreadable = true;
                self.view_prefs = None;
            }
        }
        self.view = Some(view);
    }

    /// Sends the pending batch if nothing is on its way and the spacing has passed.
    fn pump(&mut self, effects: &mut Effects<'_>) {
        if self.in_flight.is_some() || self.spacing.is_some() || self.fetch.is_some() {
            return;
        }
        let Some(server) = &self.server else {
            return;
        };
        let mut batch = std::mem::take(&mut self.pending);
        let mut patch = batch.patch.clone();
        let mut base = None;
        if batch.writes_prefs() {
            match server.synced_prefs() {
                Ok(snapshot) => {
                    let mut keybinds = snapshot.keybinds.clone();
                    batch.keybinds.retain(|edit| keybinds.apply(edit));
                    if batch.writes_prefs() {
                        let mut next = snapshot.clone();
                        batch.apply_prefs(&mut next);
                        patch.synced_preferences = Some(wire_snapshot(next.encode()));
                        base = server
                            .has_synced_preferences()
                            .then(|| PrefsBase(snapshot.to_bytes()));
                    }
                }
                // No synced write on a snapshot that cannot be read: those changes wait.
                Err(_) => {
                    self.pending.prefs = std::mem::take(&mut batch.prefs);
                    self.pending.picker = std::mem::take(&mut batch.picker);
                    self.pending.tickets = std::mem::take(&mut batch.tickets);
                    self.pending.keybinds = std::mem::take(&mut batch.keybinds);
                    self.pending.favorite_edits = std::mem::take(&mut batch.favorite_edits);
                }
            }
        }
        if batch.is_empty() {
            self.conflicts = 0;
            return;
        }
        self.seq += 1;
        let seq = self.seq;
        let id = effects.api(ApiRequest::WriteUserSettings {
            seq,
            patch: Box::new(patch),
            prefs_base: base,
        });
        self.in_flight = Some(InFlight { id, seq, batch });
        self.spacing = Some(effects.schedule(SPACING));
        self.rebuild();
    }
}

/// A snapshot as the wire carries it: the empty one is `null`, as the original sends it
/// (`UserSettings.ts:1097-1098`; #1212).
fn wire_snapshot(encoded: String) -> Option<String> {
    (!encoded.is_empty()).then_some(encoded)
}

/// The toast of a refused write: the server's message, else the error's own text.
fn refusal_text(error: &CoreError) -> String {
    match error {
        CoreError::Http { message, .. } if !message.trim().is_empty() => message.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use fluxer_proto::{Theme, TimeFormat};
    use serde_json::json;

    use super::*;
    use crate::effect::Effect;

    /// A sent write: when (store milliseconds), its id, `seq`, body and base.
    struct Sent {
        at_ms: u64,
        id: EffectId,
        seq: u64,
        patch: UserSettingsPatch,
        base: Option<PrefsBase>,
    }

    /// The queue with a clock of its own: timers fire when [`Harness::advance`] passes them.
    struct Harness {
        queue: SettingsQueue,
        next_id: u64,
        now_ms: u64,
        timers: Vec<(TimerId, u64)>,
        sent: Vec<Sent>,
        fetches: Vec<EffectId>,
        toast: Option<String>,
        /// What the fake server holds.
        server: UserSettings,
    }

    fn settings(value: serde_json::Value) -> UserSettings {
        UserSettings::from(value)
    }

    fn snapshot(skin_tone: &str) -> String {
        let mut prefs = SyncedPreferences::default();
        skin_tone.clone_into(&mut prefs.skin_tone);
        prefs.encode()
    }

    fn theme(theme: Theme) -> SettingsAction {
        SettingsAction::Write(Box::new(UserSettingsPatch {
            theme: Some(theme),
            ..UserSettingsPatch::default()
        }))
    }

    fn time_format(format: TimeFormat) -> SettingsAction {
        SettingsAction::Write(Box::new(UserSettingsPatch {
            time_format: Some(format),
            ..UserSettingsPatch::default()
        }))
    }

    impl Harness {
        /// After `READY` with `server`.
        fn new(server: UserSettings) -> Self {
            let mut harness = Self {
                queue: SettingsQueue::default(),
                next_id: 1,
                now_ms: 0,
                timers: Vec::new(),
                sent: Vec::new(),
                fetches: Vec::new(),
                toast: None,
                server: server.clone(),
            };
            harness.event(&CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
                server,
            )));
            harness
        }

        fn event(&mut self, event: &CoreEvent) {
            let mut effects = Effects::new(&mut self.next_id);
            self.queue.reduce(event, &mut self.toast, &mut effects);
            for effect in effects.finish() {
                match effect {
                    Effect::Api {
                        id,
                        req:
                            ApiRequest::WriteUserSettings {
                                seq,
                                patch,
                                prefs_base,
                            },
                    } => self.sent.push(Sent {
                        at_ms: self.now_ms,
                        id,
                        seq,
                        patch: *patch,
                        base: prefs_base,
                    }),
                    Effect::Api {
                        id,
                        req: ApiRequest::FetchUserSettings,
                    } => self.fetches.push(id),
                    Effect::Schedule { id, after } => {
                        let after = u64::try_from(after.as_millis()).unwrap_or(u64::MAX);
                        self.timers.push((id, self.now_ms + after));
                    }
                    other => panic!("unexpected effect {other:?}"),
                }
            }
        }

        fn act(&mut self, action: SettingsAction) {
            self.event(&CoreEvent::User(UserAction::Settings(action)));
        }

        /// Moves the clock on, firing every timer passed, in order.
        fn advance(&mut self, ms: u64) {
            let target = self.now_ms + ms;
            loop {
                let due = self
                    .timers
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, at))| *at <= target)
                    .min_by_key(|(_, (_, at))| *at)
                    .map(|(index, _)| index);
                let Some(index) = due else { break };
                let (id, at) = self.timers.remove(index);
                self.now_ms = at;
                self.event(&CoreEvent::Timer(id));
            }
            self.now_ms = target;
        }

        /// The fake server takes the last write and answers it.
        fn answer_last(&mut self) {
            let sent = self.sent.last().expect("a write was sent");
            let mut patch = sent.patch.clone();
            patch.synced_preferences_base_hash = None;
            let seq = sent.seq;
            self.server.apply(&patch);
            let settings = Box::new(self.server.clone());
            self.event(&CoreEvent::Api(ApiResult::UserSettingsWritten {
                seq,
                settings,
            }));
        }

        fn refuse_last(&mut self, error: CoreError) {
            let id = self.sent.last().expect("a write was sent").id;
            self.event(&CoreEvent::EffectFailed { id, error });
        }

        fn shown(&self) -> &UserSettings {
            self.queue.settings().expect("settings shown")
        }
    }

    fn refusal(code: &str, message: &str) -> CoreError {
        CoreError::Http {
            status: 400,
            code: Some(code.to_owned()),
            message: message.to_owned(),
        }
    }

    #[test]
    fn changes_merge_into_one_pending_patch() {
        let mut h = Harness::new(settings(json!({"theme": "dark"})));
        h.act(theme(Theme::Light));
        assert_eq!(h.sent.len(), 1);
        h.act(theme(Theme::Coal));
        h.act(time_format(TimeFormat::TwentyFourHour));
        h.act(theme(Theme::System));
        assert_eq!(h.sent.len(), 1, "nothing more while the first is out");
        h.answer_last();
        h.advance(500);
        assert_eq!(h.sent.len(), 2);
        assert_eq!(
            h.sent[1].patch,
            UserSettingsPatch {
                theme: Some(Theme::System),
                time_format: Some(TimeFormat::TwentyFourHour),
                ..UserSettingsPatch::default()
            },
            "one patch, each member at its last value"
        );
    }

    #[test]
    fn one_request_in_flight() {
        let mut h = Harness::new(settings(json!({})));
        h.act(theme(Theme::Light));
        h.advance(5_000);
        h.act(theme(Theme::Coal));
        h.advance(5_000);
        assert_eq!(
            h.sent.len(),
            1,
            "no second request before the first is answered"
        );
        h.answer_last();
        assert_eq!(
            h.sent.len(),
            2,
            "the spacing has long passed: sent on the answer"
        );
    }

    #[test]
    fn next_send_waits_for_the_answer_and_500_ms() {
        let mut h = Harness::new(settings(json!({})));
        h.act(theme(Theme::Light));
        h.act(theme(Theme::Coal));
        // Answered at once: the spacing still holds the next one back.
        h.answer_last();
        assert_eq!(h.sent.len(), 1);
        h.advance(499);
        assert_eq!(h.sent.len(), 1);
        h.advance(1);
        assert_eq!(h.sent.len(), 2);
        assert_eq!(h.sent[1].at_ms, 500);
        // The spacing is over, the answer is not: still held.
        h.act(theme(Theme::System));
        h.advance(2_000);
        assert_eq!(h.sent.len(), 2);
        h.answer_last();
        assert_eq!(h.sent.len(), 3);
        assert_eq!(h.sent[2].at_ms, 2_500);
    }

    #[test]
    fn a_hundred_changes_in_a_second_send_at_most_two_requests() {
        let mut h = Harness::new(settings(json!({})));
        for step in 0..100_u64 {
            let format = if step % 2 == 0 {
                TimeFormat::TwelveHour
            } else {
                TimeFormat::TwentyFourHour
            };
            h.act(time_format(format));
            // The server answers whatever is out at once.
            if h.queue.in_flight.is_some() {
                h.answer_last();
            }
            h.advance(10);
        }
        let in_the_second = h.sent.iter().filter(|sent| sent.at_ms < 1_000).count();
        assert!(in_the_second <= 2, "{in_the_second} requests in one second");
        // And the last value is the one shown and, in the end, written.
        assert_eq!(h.shown().time_format(), TimeFormat::TwentyFourHour);
        h.answer_last();
        h.advance(1_000);
        h.answer_last();
        assert_eq!(h.server.time_format(), TimeFormat::TwentyFourHour);
    }

    #[test]
    fn answer_replaces_all_but_pending_members() {
        let mut h = Harness::new(settings(json!({"theme": "dark", "developer_mode": false})));
        h.act(theme(Theme::Light));
        h.act(time_format(TimeFormat::TwelveHour));
        // Another device turned developer mode on meanwhile, and the answer says so.
        h.server.apply(&UserSettingsPatch {
            developer_mode: Some(true),
            ..UserSettingsPatch::default()
        });
        h.answer_last();
        assert!(
            h.shown().developer_mode(),
            "a member nobody changed here follows"
        );
        assert_eq!(h.shown().theme(), Theme::Light, "the answered member");
        assert_eq!(
            h.shown().time_format(),
            TimeFormat::TwelveHour,
            "a pending member keeps its change"
        );
    }

    #[test]
    fn refusal_restores_only_its_members_and_toasts() {
        let mut h = Harness::new(settings(json!({"theme": "dark", "time_format": 0})));
        h.act(theme(Theme::Light));
        h.act(time_format(TimeFormat::TwentyFourHour));
        h.refuse_last(refusal("INVALID_FORM_BODY", "Theme is not allowed"));
        assert_eq!(
            h.shown().theme(),
            Theme::Dark,
            "the refused member is the server's"
        );
        assert_eq!(
            h.shown().time_format(),
            TimeFormat::TwentyFourHour,
            "the later change stays"
        );
        assert_eq!(h.toast.as_deref(), Some("Theme is not allowed"));
        h.advance(500);
        assert_eq!(h.sent.len(), 2);
        assert_eq!(
            h.sent[1].patch.theme, None,
            "the refused member is not sent again"
        );
        assert_eq!(
            h.sent[1].patch.time_format,
            Some(TimeFormat::TwentyFourHour)
        );
    }

    #[test]
    fn remote_update_does_not_overwrite_a_pending_member() {
        let mut h = Harness::new(settings(json!({"theme": "dark", "time_format": 0})));
        h.act(theme(Theme::Light));
        h.act(time_format(TimeFormat::TwelveHour));
        let remote = settings(json!({"theme": "coal", "time_format": 2, "developer_mode": true}));
        h.event(&CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
            remote,
        )));
        assert_eq!(h.shown().theme(), Theme::Light, "on its way: kept");
        assert_eq!(
            h.shown().time_format(),
            TimeFormat::TwelveHour,
            "pending: kept"
        );
        assert!(h.shown().developer_mode(), "the rest follows the update");
    }

    #[test]
    fn synced_members_build_one_snapshot_at_send_time() {
        let mut h = Harness::new(settings(json!({"synced_preferences": snapshot("1")})));
        h.act(theme(Theme::Light));
        h.act(SettingsAction::WritePrefs(vec![PrefsChange::FontSize(
            20.0,
        )]));
        h.act(SettingsAction::WritePrefs(vec![
            PrefsChange::AlwaysUnderlineLinks(true),
            PrefsChange::FontSize(18.0),
        ]));
        assert_eq!(
            h.queue
                .prefs()
                .and_then(|prefs| prefs.accessibility.font_size),
            Some(18.0),
            "shown at once"
        );
        // Another device changes the skin tone before the batch goes.
        let newer = snapshot("3");
        h.server.apply(&UserSettingsPatch {
            synced_preferences: Some(Some(newer.clone())),
            ..UserSettingsPatch::default()
        });
        h.event(&CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
            h.server.clone(),
        )));
        h.answer_last();
        h.advance(500);
        assert_eq!(h.sent.len(), 2);
        let written = h.sent[1]
            .patch
            .synced_preferences
            .clone()
            .flatten()
            .expect("one snapshot");
        let written = SyncedPreferences::decode(&written).expect("decodes");
        assert_eq!(written.accessibility.font_size, Some(18.0));
        assert!(written.accessibility.always_underline_links);
        assert_eq!(written.skin_tone, "3", "built on the newest snapshot");
        let base = SyncedPreferences::decode(&newer)
            .expect("decodes")
            .to_bytes();
        assert_eq!(h.sent[1].base, Some(PrefsBase(base)), "and based on it");
        assert_eq!(h.sent[1].patch.theme, None);
    }

    #[test]
    fn favorites_visibility_uses_the_active_account_snapshot() {
        let mut first = Harness::new(settings(json!({"synced_preferences": snapshot("1")})));
        first.act(SettingsAction::WritePrefs(vec![PrefsChange::ShowFavorites(false)]));
        assert_eq!(
            first.queue.prefs().map(|prefs| prefs.accessibility.values().show_favorites),
            Some(false),
        );
        let sent = first.sent[0]
            .patch
            .synced_preferences
            .clone()
            .flatten()
            .expect("one synced-preferences write");
        assert!(!SyncedPreferences::decode(&sent)
            .expect("sent snapshot decodes")
            .accessibility
            .values()
            .show_favorites);

        let second = Harness::new(settings(json!({"synced_preferences": snapshot("2")})));
        assert_eq!(
            second.queue.prefs().map(|prefs| prefs.accessibility.values().show_favorites),
            Some(true),
            "a fresh account snapshot keeps its own default",
        );
    }

    #[test]
    fn favorites_visibility_unreadable_control_does_not_defer_a_write() {
        let mut h = Harness::new(settings(json!({"synced_preferences": "!!! not a snapshot"})));
        assert!(h.queue.prefs_unreadable());
        h.act(SettingsAction::WritePrefs(vec![PrefsChange::ShowFavorites(false)]));
        assert!(h.sent.is_empty());
        h.event(&CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
            settings(json!({"synced_preferences": snapshot("2")})),
        )));
        assert!(h.sent.is_empty(), "no delayed write from the previously disabled control");
        assert!(h.queue.prefs().unwrap().accessibility.values().show_favorites);
        h.act(SettingsAction::WritePrefs(vec![PrefsChange::ShowFavorites(false)]));
        assert_eq!(h.sent.len(), 1);
        assert!(!h.queue.prefs().unwrap().accessibility.values().show_favorites);
    }

    #[test]
    fn prefs_conflict_rebuilds_on_the_newest_snapshot() {
        let mut h = Harness::new(settings(json!({"synced_preferences": snapshot("1")})));
        h.act(SettingsAction::WritePrefs(vec![
            PrefsChange::DimStrikethroughText(true),
        ]));
        assert_eq!(h.sent.len(), 1);
        h.refuse_last(CoreError::Http {
            status: 409,
            code: Some(SYNCED_PREFERENCES_CONFLICT.to_owned()),
            message: "Your preferences changed on another device".to_owned(),
        });
        assert_eq!(h.toast, None, "a conflict is not a refusal");
        assert_eq!(h.fetches.len(), 1, "the settings are fetched");
        assert_eq!(
            h.queue
                .prefs()
                .and_then(|prefs| prefs.accessibility.dim_strikethrough_text),
            Some(true),
            "the change still shows"
        );
        let newest = snapshot("4");
        h.event(&CoreEvent::Api(ApiResult::UserSettingsFetched(Box::new(
            settings(json!({"synced_preferences": newest})),
        ))));
        h.advance(500);
        assert_eq!(h.sent.len(), 2, "sent again");
        let written = h.sent[1]
            .patch
            .synced_preferences
            .clone()
            .flatten()
            .expect("snapshot");
        let written = SyncedPreferences::decode(&written).expect("decodes");
        assert_eq!(written.skin_tone, "4");
        assert_eq!(written.accessibility.dim_strikethrough_text, Some(true));
        let base = SyncedPreferences::decode(&newest)
            .expect("decodes")
            .to_bytes();
        assert_eq!(h.sent[1].base, Some(PrefsBase(base)));
        // Three conflicts in a row are rebuilt; the fourth is a refusal.
        let conflict = || CoreError::Http {
            status: 409,
            code: Some(SYNCED_PREFERENCES_CONFLICT.to_owned()),
            message: "conflict".to_owned(),
        };
        for round in 2..=usize::from(MAX_CONFLICT_RETRIES) {
            h.refuse_last(conflict());
            assert_eq!(h.fetches.len(), round);
            h.event(&CoreEvent::Api(ApiResult::UserSettingsFetched(Box::new(
                settings(json!({"synced_preferences": newest})),
            ))));
            h.advance(500);
            assert_eq!(h.sent.len(), round + 1);
        }
        h.refuse_last(conflict());
        assert_eq!(h.fetches.len(), usize::from(MAX_CONFLICT_RETRIES));
        assert_eq!(h.toast.as_deref(), Some("conflict"));
        assert_eq!(
            h.queue
                .prefs()
                .and_then(|prefs| prefs.accessibility.dim_strikethrough_text),
            None,
            "given up: the server's value"
        );
    }

    #[test]
    fn undecodable_prefs_block_every_synced_write() {
        let mut h = Harness::new(settings(
            json!({"synced_preferences": "!!! not a snapshot", "theme": "dark"}),
        ));
        assert!(h.queue.prefs_unreadable());
        h.act(SettingsAction::WritePrefs(vec![PrefsChange::FontSize(
            20.0,
        )]));
        h.advance(5_000);
        assert!(h.sent.is_empty(), "nothing synced is written");
        h.act(theme(Theme::Light));
        assert_eq!(h.sent.len(), 1, "a plain member still goes");
        assert_eq!(h.sent[0].patch.synced_preferences, None);
        assert_eq!(h.sent[0].base, None);
        assert_eq!(h.sent[0].patch.theme, Some(Theme::Light));
        h.answer_last();
        h.advance(5_000);
        assert_eq!(h.sent.len(), 1, "still nothing synced");
        // A readable snapshot arrives: the change waiting goes on it.
        h.event(&CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
            settings(json!({"synced_preferences": snapshot("2")})),
        )));
        assert_eq!(h.sent.len(), 2);
        let written = h.sent[1]
            .patch
            .synced_preferences
            .clone()
            .flatten()
            .expect("snapshot");
        assert_eq!(
            SyncedPreferences::decode(&written)
                .expect("decodes")
                .accessibility
                .font_size,
            Some(20.0)
        );
    }

    #[test]
    fn a_patch_never_carries_the_callers_synced_members() {
        let mut h = Harness::new(settings(json!({"synced_preferences": snapshot("1")})));
        h.act(SettingsAction::Write(Box::new(UserSettingsPatch {
            synced_preferences: Some(Some(String::new())),
            synced_preferences_base_hash: Some("00".to_owned()),
            developer_mode: Some(true),
            ..UserSettingsPatch::default()
        })));
        assert_eq!(h.sent[0].patch.synced_preferences, None);
        assert_eq!(h.sent[0].patch.synced_preferences_base_hash, None);
        assert_eq!(h.sent[0].patch.developer_mode, Some(true));
    }

    #[test]
    fn a_rate_limited_write_goes_again_after_the_wait() {
        let mut h = Harness::new(settings(json!({})));
        h.act(theme(Theme::Light));
        h.refuse_last(CoreError::RateLimited {
            retry_after: Duration::from_secs(3),
        });
        assert_eq!(h.toast, None);
        assert_eq!(h.shown().theme(), Theme::Light);
        h.advance(2_999);
        assert_eq!(h.sent.len(), 1);
        h.advance(1);
        assert_eq!(h.sent.len(), 2);
        assert_eq!(h.sent[1].patch.theme, Some(Theme::Light));
    }

    /// The empty snapshot is sent as `null`, as the original sends it
    /// (`UserSettings.ts:1097-1098`), with the base it was built on (#1212); a snapshot with
    /// something in it is sent as its base64.
    #[test]
    fn the_empty_snapshot_goes_out_as_null() {
        let mut h = Harness::new(settings(json!({"synced_preferences": snapshot("1")})));
        h.act(SettingsAction::WritePrefs(vec![PrefsChange::SanitizeUrls(
            true,
        )]));
        let sent = h.sent[0].patch.synced_preferences.clone().flatten();
        let written =
            SyncedPreferences::decode(sent.as_deref().expect("a snapshot")).expect("decodes");
        assert!(written.sanitize_urls, "sanitize_urls is a queue member");
        assert_eq!(written.skin_tone, "1", "built on the server's snapshot");
        h.answer_last();
        h.advance(500);

        // A snapshot with only `sanitize_urls` set, turned off: nothing is left.
        let mut only = SyncedPreferences::default();
        PrefsChange::SanitizeUrls(true).apply_to(&mut only);
        let mut h = Harness::new(settings(json!({"synced_preferences": only.encode()})));
        h.act(SettingsAction::WritePrefs(vec![PrefsChange::SanitizeUrls(
            false,
        )]));
        assert_eq!(h.sent[0].patch.synced_preferences, Some(None));
        assert_eq!(
            serde_json::to_value(&h.sent[0].patch).expect("serialises")["synced_preferences"],
            serde_json::Value::Null
        );
        assert_eq!(h.sent[0].base, Some(PrefsBase(only.to_bytes())));
        h.answer_last();
        assert_eq!(
            h.queue.prefs().map(|prefs| prefs.sanitize_urls),
            Some(false)
        );
    }

    /// `keybinds` (111): "a", enabled, with an unknown field; "b", unassigned, on a gamepad.
    const KEYBINDS: &[u8] =
        b"\xFA\x06\x12\x0A\x07\x0A\x01a\x20\x01\x78\x07\x0A\x07\x0A\x01b\x1A\x02\x68\x03";
    /// [`KEYBINDS`] with "a" disabled.
    const A_DISABLED: &[u8] =
        b"\xFA\x06\x10\x0A\x05\x0A\x01a\x78\x07\x0A\x07\x0A\x01b\x1A\x02\x68\x03";
    /// [`KEYBINDS`] after another device removed "a".
    const A_REMOVED: &[u8] = b"\xFA\x06\x09\x0A\x07\x0A\x01b\x1A\x02\x68\x03";

    fn with_keybinds(skin_tone: &str, keybinds: &[u8]) -> UserSettings {
        let mut raw = SyncedPreferences::decode(&snapshot(skin_tone))
            .expect("decodes")
            .to_bytes();
        raw.extend_from_slice(keybinds);
        let prefs = SyncedPreferences::from_bytes(raw).expect("decodes");
        settings(json!({"synced_preferences": prefs.encode()}))
    }

    fn enable_keybind(id: &str, enabled: bool) -> SettingsAction {
        SettingsAction::EditSyncedKeybind(Box::new(KeybindEdit {
            id: id.to_owned(),
            enabled: Some(enabled),
            combo: None,
        }))
    }

    fn written(sent: &Sent) -> SyncedPreferences {
        let encoded = sent.patch.synced_preferences.clone().flatten();
        SyncedPreferences::decode(&encoded.expect("a snapshot")).expect("decodes")
    }

    fn conflict() -> CoreError {
        CoreError::Http {
            status: 409,
            code: Some(SYNCED_PREFERENCES_CONFLICT.to_owned()),
            message: "conflict".to_owned(),
        }
    }

    fn favorite(channel: &str, desired: bool) -> SettingsAction {
        SettingsAction::EditFavoriteChannel(FavoriteChannelEdit {
            channel_id: channel.to_owned(),
            guild_id: "guild-1".to_owned(),
            favorite: desired,
        })
    }

    #[test]
    fn favorite_membership_rebases_and_refusal_preserves_other_fields() {
        let mut h = Harness::new(with_keybinds("1", KEYBINDS));
        h.act(favorite("channel-1", true));
        let first = written(&h.sent[0]);
        assert_eq!(first.favorites.channels.len(), 1);
        assert!(first.to_bytes().ends_with(KEYBINDS));
        assert_eq!(first.skin_tone, "1");
        // Another device added a distinct favorite while our edit was in flight.
        let mut remote = SyncedPreferences::from_bytes(KEYBINDS.to_vec()).expect("snapshot");
        remote.skin_tone = "2".into();
        remote.favorites.apply_channel(&FavoriteChannelEdit {
            channel_id: "remote-2".into(), guild_id: "guild-1".into(), favorite: true,
        });
        h.event(&CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
            settings(json!({"synced_preferences": remote.encode()})),
        )));
        let shown = h.queue.prefs().expect("snapshot");
        assert_eq!(shown.favorites.channels.len(), 2);
        assert_eq!(shown.skin_tone, "2");
        h.refuse_last(refusal("INVALID_FORM_BODY", "rejected"));
        assert_eq!(h.queue.prefs().map(|prefs| &prefs.favorites), Some(&remote.favorites));
        assert_eq!(h.queue.prefs().map(|prefs| &prefs.keybinds), Some(&remote.keybinds));
    }

    #[test]
    fn favorite_category_operations_replay_in_order_with_membership() {
        let mut prefs = SyncedPreferences::from_bytes(KEYBINDS.to_vec()).expect("snapshot");
        let membership = FavoriteChannelEdit {
            channel_id: "channel".into(),
            guild_id: "guild".into(),
            favorite: true,
        };
        let category = FavoriteCategoryEdit::Upsert {
            category_id: "category".into(),
            name: Some("Work".into()),
            position: None,
        };
        let movement = FavoriteChannelCategoryEdit {
            channel_id: "channel".into(),
            guild_id: "guild".into(),
            category_id: Some("category".into()),
        };
        let mut first = Batch {
            favorite_edits: vec![
                FavoriteEdit::Membership(membership.clone()),
                FavoriteEdit::Category(category),
            ],
            ..Batch::default()
        };
        let second = Batch {
            favorite_edits: vec![
                FavoriteEdit::Move(movement.clone()),
                FavoriteEdit::Membership(FavoriteChannelEdit {
                    favorite: false,
                    ..membership.clone()
                }),
                FavoriteEdit::Membership(membership),
                FavoriteEdit::Collapse(FavoriteCategoryCollapse {
                    category_id: "category".into(),
                    collapsed: true,
                }),
            ],
            ..Batch::default()
        };
        first.merge(&second);
        first.apply_prefs(&mut prefs);
        assert_eq!(prefs.favorites.channels.len(), 1);
        assert!(
            prefs.favorites.channels[0].parent_id.is_none(),
            "remove/re-add must not replay stale move after membership"
        );
        assert_eq!(prefs.favorites.collapsed_category_ids, ["category"]);
        assert!(prefs.to_bytes().ends_with(KEYBINDS));
    }

    #[test]
    fn favorite_reorder_replays_against_remote_channels_after_conflict() {
        use fluxer_proto::prefs::{FavoriteCategory, FavoriteChannel, FavoriteChannelReorderEdit};

        let mut initial = SyncedPreferences::default();
        initial.favorites.categories.push(FavoriteCategory {
            id: "work".into(),
            name: "Work".into(),
            position: 0,
            ..FavoriteCategory::default()
        });
        initial.favorites.channels = ["a", "b", "c"]
            .into_iter()
            .enumerate()
            .map(|(position, channel_id)| FavoriteChannel {
                channel_id: channel_id.into(),
                guild_id: "guild".into(),
                parent_id: Some("work".into()),
                position: i32::try_from(position).expect("three channels"),
                ..FavoriteChannel::default()
            })
            .collect();
        let mut h = Harness::new(settings(json!({"synced_preferences": initial.encode()})));
        h.act(SettingsAction::ReorderFavoriteChannel(FavoriteChannelReorderEdit {
            channel_id: "c".into(),
            guild_id: "guild".into(),
            category_id: Some("work".into()),
            before_channel_id: Some("a".into()),
        }));
        assert_eq!(
            h.queue
                .prefs()
                .unwrap()
                .favorites
                .channels
                .iter()
                .map(|channel| channel.channel_id.as_str())
                .collect::<Vec<_>>(),
            ["c", "a", "b"]
        );

        h.refuse_last(CoreError::Http {
            status: 409,
            code: Some(SYNCED_PREFERENCES_CONFLICT.to_owned()),
            message: "conflict".to_owned(),
        });
        let mut remote = initial;
        remote.favorites.channels.push(FavoriteChannel {
            channel_id: "remote".into(),
            guild_id: "remote-guild".into(),
            parent_id: Some("work".into()),
            position: 3,
            ..FavoriteChannel::default()
        });
        h.event(&CoreEvent::Api(ApiResult::UserSettingsFetched(Box::new(settings(
            json!({"synced_preferences": remote.encode()}),
        )))));
        h.advance(500);
        let written = written(h.sent.last().expect("rebased write"));
        assert_eq!(
            written
                .favorites
                .channels
                .iter()
                .map(|channel| channel.channel_id.as_str())
                .collect::<Vec<_>>(),
            ["c", "a", "b", "remote"]
        );
        assert_eq!(
            written
                .favorites
                .channels
                .iter()
                .map(|channel| channel.position)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn other_synced_writes_keep_the_keybinds() {
        let mut h = Harness::new(with_keybinds("1", KEYBINDS));
        h.act(SettingsAction::WritePrefs(vec![PrefsChange::SanitizeUrls(
            true,
        )]));
        let written = written(&h.sent[0]);
        assert!(written.sanitize_urls);
        assert!(written.to_bytes().ends_with(KEYBINDS));
    }

    #[test]
    fn a_keybind_edit_is_made_on_the_newest_snapshot() {
        let mut h = Harness::new(with_keybinds("1", KEYBINDS));
        h.act(enable_keybind("a", false));
        assert_eq!(h.sent.len(), 1);
        assert!(written(&h.sent[0]).to_bytes().ends_with(A_DISABLED));
        let shown = h.queue.prefs().expect("readable");
        assert!(!shown.keybinds.custom_keybinds()[0].enabled, "at once");

        h.refuse_last(conflict());
        let newest = with_keybinds("4", KEYBINDS);
        let base = newest.synced_prefs().expect("decodes").to_bytes();
        h.event(&CoreEvent::Api(ApiResult::UserSettingsFetched(Box::new(
            newest,
        ))));
        h.advance(500);
        assert_eq!(h.sent.len(), 2);
        let second = written(&h.sent[1]);
        assert_eq!(second.skin_tone, "4");
        assert!(second.to_bytes().ends_with(A_DISABLED));
        assert_eq!(h.sent[1].base, Some(PrefsBase(base)));
    }

    #[test]
    fn a_keybind_edit_with_nothing_to_change_sends_nothing() {
        let mut h = Harness::new(with_keybinds("1", KEYBINDS));
        h.act(enable_keybind("missing", false));
        h.act(enable_keybind("a", true));
        h.act(enable_keybind("b", false));
        assert!(h.sent.is_empty());
        assert!(!h.queue.busy());

        // Changed and changed back while another write is out.
        h.act(theme(Theme::Light));
        h.act(enable_keybind("a", false));
        h.act(enable_keybind("a", true));
        h.answer_last();
        h.advance(5_000);
        assert_eq!(h.sent.len(), 1);
        assert!(!h.queue.busy());

        let mut h = Harness::new(settings(json!({"synced_preferences": "!!!"})));
        h.act(enable_keybind("a", false));
        assert!(!h.queue.busy(), "an unreadable snapshot takes no edit");
    }

    #[test]
    fn a_keybind_removed_elsewhere_is_not_written_back() {
        let mut h = Harness::new(with_keybinds("1", KEYBINDS));
        h.act(enable_keybind("a", false));
        h.refuse_last(conflict());
        h.event(&CoreEvent::Api(ApiResult::UserSettingsFetched(Box::new(
            with_keybinds("1", A_REMOVED),
        ))));
        h.advance(5_000);
        assert_eq!(h.sent.len(), 1);
        assert!(!h.queue.busy());
        let shown = h.queue.prefs().expect("readable");
        assert!(shown.to_bytes().ends_with(A_REMOVED));
    }

    proptest::proptest! {
        /// Whatever the user does and however fast the server answers, no ten seconds see
        /// more than 20 writes (the server's limit).
        #[test]
        fn at_most_twenty_writes_in_any_ten_seconds(
            steps in proptest::collection::vec((0_u8..4, 0_u64..400), 1..400),
        ) {
            let mut h = Harness::new(settings(json!({})));
            for (kind, wait) in steps {
                match kind {
                    0 => h.act(theme(Theme::Light)),
                    1 => h.act(time_format(TimeFormat::TwelveHour)),
                    2 if h.queue.in_flight.is_some() => h.answer_last(),
                    3 if h.queue.in_flight.is_some() => {
                        h.refuse_last(refusal("INVALID_FORM_BODY", "no"));
                    }
                    _ => {}
                }
                h.advance(wait);
            }
            for (index, first) in h.sent.iter().enumerate() {
                let window = h.sent[index..]
                    .iter()
                    .take_while(|later| later.at_ms < first.at_ms + 10_000)
                    .count();
                proptest::prop_assert!(window <= 20, "{window} writes in ten seconds");
            }
        }
    }
}
