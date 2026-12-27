//! Settings → Voice & video → "Entrance sound"
//! (`fork:fluxer_app/src/features/user/components/modals/tabs/components/EntranceSoundSection.{tsx,module.css}`
//! with `hooks/useEntranceSound.ts`): the user's library of entrance sounds and which one
//! plays in which scope.
//!
//! ```text
//! +----------------------------------------------------+
//! | Applies to                                         |
//! | Used in this community. If you do not set one, …   |
//! | [globe] All communities and DMs                    |
//! | [users] All communities                            |
//! | [chat]  Direct messages                            |
//! | (F)     Forked                                 (v) |
//! | Community overrides                                |
//! | (S) Second Guild                                   |
//! +----------------------------------------------------+
//! | Sound for this scope              [ ta-da (2.4s) v]|
//! | [>] ta-da  2.4s                 (Set here)         |
//! | [Upload new]  Library: 2 of 8                      |
//! | [>] Door   1.3s                              [del] |
//! | [>] ta-da  2.4s · Active here                [del] |
//! +----------------------------------------------------+
//! ```
//!
//! [`model`] is the testable half: the store's `entrance_settings` selector for the scope
//! the user picked ([`EntranceViewState::scope`], starting at the guild the settings were
//! opened from, else the global scope, as the original) in the original's words. [`update`]
//! turns what the user did into store actions or into requests the shell runs: the open
//! dialog ([`PickRequest`]), reading the picked file ([`FileRequest`], at most
//! [`MAX_SOURCE_BYTES`]) and the [`trimmer`] with [`trimmer::ENTRANCE`] (outline and trim),
//! whose selection is uploaded with `UserAction::UploadEntranceSound`, selected for the
//! scope. "Delete from library" asks first ([`confirm`]). The original's toasts and error
//! modals are a line under the actions ([`StatusMessage`]), said once the store has the
//! server's answer.
//!
//! Without the instance's `feature_voice_entrance_sounds` limit, the section only says that
//! custom entrance sounds are not enabled (the premium upsell of the original is not built:
//! the fork instance has no premium).

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use flaxative_core::selectors::profile::PRODUCT_NAME;
use flaxative_core::selectors::{EntranceSettingsModel, ScopeTile, entrance_settings};
use flaxative_core::voice::{EntranceError, MAX_SOUND_BYTES, SoundBytes};
use flaxative_core::{App, MediaImage, SettingsTab, UserAction};
use fluxer_proto::models::soundboard::{ENTRANCE_SOUND_MAX_BYTES, ENTRANCE_SOUND_MAX_PER_USER};
use fluxer_proto::{EntranceSoundScope, Snowflake};
use iced::widget::{Column, button, column, container, row, space, stack, svg, text};
use iced::{Center, Color, ContentFit, Fill, Padding, Pixels, border};

use super::control_row;
use crate::Element;
use crate::files::{FileError, PickedFile};
use crate::images::Images;
use crate::screens::main::soundboard::{confirm, trimmer};
use crate::screens::settings::{Choice, dropdown, section};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};

/// The section's title (`ENTRANCE_SOUND_DESCRIPTOR`).
pub const TITLE: &str = "Entrance sound";
pub const APPLIES_TO: &str = "Applies to";
pub const COMMUNITY_OVERRIDES: &str = "Community overrides";
pub const SOUND_FOR_THIS_SCOPE: &str = "Sound for this scope";
/// `SUMMARY_NONE_DESCRIPTOR`: the dropdown's first entry.
pub const NONE: &str = "None";
pub const PREVIEW_SOUND: &str = "Preview sound";
pub const SET_HERE: &str = "Set here";
pub const INHERITED: &str = "Inherited";
pub const NO_SOUND_SET_HERE: &str = "No entrance sound set here";
pub const UPLOAD_NEW: &str = "Upload new";
pub const ACTIVE_HERE: &str = "Active here";
pub const DELETE_FROM_LIBRARY: &str = "Delete from library";
pub const NOT_ENABLED: &str = "Custom entrance sounds are not enabled on this instance.";
pub const SAVED: &str = "Entrance sound saved";
pub const REMOVED: &str = "Entrance sound removed";
pub const COULD_NOT_SAVE: &str = "Couldn't save entrance sound";
pub const COULD_NOT_REMOVE: &str = "Couldn't remove entrance sound";
/// `TRY_AGAIN_IN_A_MOMENT_DESCRIPTOR`.
pub const TRY_AGAIN: &str = "Try again in a moment.";
/// `INVALID_AUDIO_FILE_DESCRIPTOR` and `ENTRANCE_SOUND_INVALID_FORMAT_DESCRIPTOR`.
pub const INVALID_AUDIO_FILE: &str = "Invalid audio file";
pub const UNSUPPORTED_AUDIO_FILE: &str = "Unsupported audio file.";
pub const UNKNOWN_COMMUNITY: &str = "Unknown community";

/// The largest file read for the trimmer: as for a soundboard sound; the trimmer cuts it
/// down to an entrance sound.
pub const MAX_SOURCE_BYTES: usize = MAX_SOUND_BYTES;

/// The extensions and types the original's file picker accepts
/// (`ENTRANCE_SOUND_EXTENSIONS`, `ENTRANCE_SOUND_EXT_TO_MIME`).
const EXTENSIONS: [&str; 4] = ["mp3", "ogg", "m4a", "wav"];
const CONTENT_TYPES: [&str; 4] = ["audio/mpeg", "audio/ogg", "audio/mp4", "audio/wav"];

/// "Library full ({max} sounds max). Delete one before adding another."
#[must_use]
pub fn library_full() -> String {
    format!(
        "Library full ({ENTRANCE_SOUND_MAX_PER_USER} sounds max). Delete one before adding \
         another."
    )
}

/// `formatSoundDuration`: seconds with one decimal and the narrow unit, "2.4s".
#[must_use]
pub fn duration_label(duration: Duration) -> String {
    format!("{:.1}s", duration.as_secs_f64())
}

/// `getScopeLabel`.
fn scope_label(app: &App, scope: &EntranceSoundScope) -> String {
    match scope {
        EntranceSoundScope::Global => "All communities and DMs".to_owned(),
        EntranceSoundScope::Guilds => "All communities".to_owned(),
        EntranceSoundScope::Dms => "Direct messages".to_owned(),
        EntranceSoundScope::Guild(guild_id) => app
            .guilds
            .by_id
            .get(guild_id)
            .map(|record| record.guild.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| UNKNOWN_COMMUNITY.to_owned()),
    }
}

/// `getScopeDescription`: under a tile's label.
fn scope_description(scope: &EntranceSoundScope) -> &'static str {
    match scope {
        EntranceSoundScope::Global => {
            "Used by default unless a community or DM sound overrides it."
        }
        EntranceSoundScope::Guilds => "Used in communities that do not have their own sound.",
        EntranceSoundScope::Dms => "Used for all direct-message calls.",
        EntranceSoundScope::Guild(_) => "Used only in this community.",
    }
}

/// `getScopeHint`: under "Applies to", for the chosen scope.
fn scope_hint(scope: &EntranceSoundScope) -> String {
    match scope {
        EntranceSoundScope::Global => "Your fallback entrance sound for all communities and \
                                       direct messages. More specific settings override it."
            .to_owned(),
        EntranceSoundScope::Guilds => {
            "Used in communities that do not have their own sound set.".to_owned()
        }
        EntranceSoundScope::Dms => "Used in direct-message calls. If you do not set one, your \
                                    global sound is used instead."
            .to_owned(),
        EntranceSoundScope::Guild(_) => format!(
            "Used in this community. If you do not set one, {PRODUCT_NAME} falls back to your \
             community default, then your global default."
        ),
    }
}

/// `deriveLibraryName`: the file's name without its extension, at most 32 characters;
/// "Entrance sound" when nothing is left.
#[must_use]
pub fn library_name(file_name: &str) -> String {
    let trimmed = file_name.trim();
    let base = match trimmed.rfind('.') {
        Some(dot) if dot > 0 => &trimmed[..dot],
        _ => trimmed,
    };
    if base.is_empty() {
        return flaxative_core::voice::DEFAULT_ENTRANCE_SOUND_NAME.to_owned();
    }
    base.chars().take(32).collect()
}

/// `isValidEntranceSoundFile`'s type check: a known extension or type.
fn is_audio_file(file: &PickedFile) -> bool {
    let extension = file
        .name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    extension.is_some_and(|extension| EXTENSIONS.contains(&extension.as_str()))
        || CONTENT_TYPES.contains(&file.content_type.as_str())
}

/// Ids of the open dialogs and reads, so that an answer for an earlier one is dropped.
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

/// What a change asked of the store was, for the line said once it is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Save,
    Remove,
}

/// The change sent to the store whose answer is awaited or was said.
#[derive(Clone, Debug, PartialEq)]
struct Sent {
    change: Change,
    /// The store took it up (an operation was pending since).
    seen_pending: bool,
    /// The store's error when it was sent: a refusal is a new one.
    error_before: Option<EntranceError>,
}

/// What the section keeps itself: the chosen scope, the open dialogs, the file on its way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntranceViewState {
    /// The scope the user chose; `None`: the current guild's, else the global one.
    pub scope: Option<EntranceSoundScope>,
    /// `LoadEntranceSounds` was sent since the page opened.
    load_sent: bool,
    /// The sound whose deletion waits for a confirmation.
    pub confirm: Option<Snowflake>,
    /// The trimmer of the file that was read, until its selection is used or cancelled.
    pub trimmer: Option<trimmer::State>,
    /// The name the trimmed file is uploaded under.
    upload_name: String,
    /// Why the picked file was not taken.
    file_error: Option<String>,
    /// The last change sent to the store.
    sent: Option<Sent>,
    /// The open dialog or read waited for.
    request: u64,
}

impl EntranceViewState {
    /// Takes in a new snapshot: when the page is not open everything is forgotten; when it
    /// opens, the library is asked for once (`useEffect(() => EntranceSoundLibrary.load())`).
    pub fn sync(&mut self, app: &App) -> Option<UserAction> {
        if app.ui.settings != Some(SettingsTab::VoiceVideo) {
            if *self != Self::default() {
                *self = Self::default();
            }
            return None;
        }
        if let Some(sent) = &mut self.sent
            && app.voice.entrance_library.pending.is_some()
        {
            sent.seen_pending = true;
        }
        if self.load_sent {
            return None;
        }
        self.load_sent = true;
        Some(UserAction::LoadEntranceSounds)
    }

    fn send(&mut self, change: Change, app: &App) {
        self.file_error = None;
        self.sent = Some(Sent {
            change,
            seen_pending: false,
            error_before: app.voice.entrance_library.error.clone(),
        });
    }
}

/// The scope the section shows: the chosen one, else the current guild's, else global.
#[must_use]
pub fn current_scope(app: &App, state: &EntranceViewState) -> EntranceSoundScope {
    state.scope.unwrap_or_else(|| {
        current_guild(app).map_or(EntranceSoundScope::Global, EntranceSoundScope::Guild)
    })
}

/// The guild the settings were opened from (`SelectedGuild.selectedGuildId`), when known.
fn current_guild(app: &App) -> Option<Snowflake> {
    app.ui
        .selected_guild
        .filter(|guild_id| app.guilds.by_id.contains_key(guild_id))
}

/// The open dialog the section waits for: the shell shows it and answers with
/// [`Self::answer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickRequest {
    request: u64,
}

impl PickRequest {
    /// The message that hands the picked file (none: cancelled) to the section.
    #[must_use]
    pub fn answer(&self, file: Option<PickedFile>) -> Message {
        Message::Picked {
            request: self.request,
            file,
        }
    }
}

/// The file the section waits for: the shell reads at most `max_bytes` of `path` and
/// answers with [`Self::answer`]. `Debug` leaves the path out.
#[derive(Clone, PartialEq, Eq)]
pub struct FileRequest {
    request: u64,
    pub path: PathBuf,
    pub max_bytes: usize,
    name: String,
    content_type: String,
}

impl fmt::Debug for FileRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileRequest")
            .field("max_bytes", &self.max_bytes)
            .field("content_type", &self.content_type)
            .finish_non_exhaustive()
    }
}

impl FileRequest {
    /// The message that hands the file's bytes (or why there are none) to the section.
    #[must_use]
    pub fn answer(&self, result: Result<SoundBytes, FileError>) -> Message {
        Message::Read {
            request: self.request,
            name: self.name.clone(),
            content_type: self.content_type.clone(),
            result,
        }
    }
}

/// What the user did in the section, or what the shell answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A scope tile was clicked.
    SelectScope(EntranceSoundScope),
    /// "Sound for this scope": a library sound, or "None".
    SetSound(Option<Snowflake>),
    /// A preview button.
    Preview(Snowflake),
    /// "Upload new".
    Upload,
    /// Built by [`PickRequest::answer`].
    Picked {
        request: u64,
        file: Option<PickedFile>,
    },
    /// Built by [`FileRequest::answer`].
    Read {
        request: u64,
        name: String,
        content_type: String,
        result: Result<SoundBytes, FileError>,
    },
    /// Something happened in the trimmer.
    Trimmer(trimmer::Message),
    /// "Delete from library" of this sound: asks first.
    Delete(Snowflake),
    ConfirmDelete,
    CancelDelete,
}

/// What the section wants after a message.
#[derive(Clone, Debug)]
pub enum Outcome {
    None,
    /// Tell the store.
    Action(UserAction),
    /// Show the open dialog.
    Pick(PickRequest),
    /// Read the picked file.
    Read(FileRequest),
    /// Outline the file for the trimmer.
    Outline(trimmer::OutlineRequest),
    /// Trim the file.
    Trim(trimmer::TrimRequest),
}

/// Applies `message` to `state`; `app` is the state it was sent for.
pub fn update(state: &mut EntranceViewState, message: Message, app: &App) -> Outcome {
    let settings = entrance_settings(app, &current_scope(app, state), current_guild(app));
    match message {
        Message::SelectScope(scope) => {
            state.scope = Some(scope);
            state.sent = None;
            state.file_error = None;
        }
        Message::SetSound(sound_id) => {
            if !settings.enabled
                || sound_id.is_some_and(|id| !settings.library.iter().any(|row| row.id == id))
            {
                return Outcome::None;
            }
            let change = if sound_id.is_some() {
                Change::Save
            } else {
                Change::Remove
            };
            state.send(change, app);
            return Outcome::Action(UserAction::SetEntranceSound {
                scope: current_scope(app, state),
                sound_id,
            });
        }
        Message::Preview(sound_id) => {
            if app.voice.soundboard.previewing {
                return Outcome::None;
            }
            return Outcome::Action(UserAction::PreviewEntranceSound(sound_id));
        }
        Message::Upload => {
            if !settings.enabled || settings.library_full || state.trimmer.is_some() {
                return Outcome::None;
            }
            state.file_error = None;
            state.request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
            return Outcome::Pick(PickRequest {
                request: state.request,
            });
        }
        Message::Picked { request, file } => {
            let Some(file) = file.filter(|_| request == state.request) else {
                return Outcome::None;
            };
            if !is_audio_file(&file) {
                state.file_error = Some(UNSUPPORTED_AUDIO_FILE.to_owned());
                return Outcome::None;
            }
            if usize::try_from(file.size).map_or(true, |size| size > MAX_SOURCE_BYTES) {
                state.file_error = Some(too_large(MAX_SOURCE_BYTES));
                return Outcome::None;
            }
            state.request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
            return Outcome::Read(FileRequest {
                request: state.request,
                path: file.path,
                max_bytes: MAX_SOURCE_BYTES,
                name: file.name,
                content_type: file.content_type,
            });
        }
        Message::Read {
            request,
            name,
            content_type,
            result,
        } => {
            if request != state.request {
                return Outcome::None;
            }
            match result {
                Ok(bytes) => {
                    state.upload_name = library_name(&name);
                    let (trim, outline) =
                        trimmer::State::new(trimmer::ENTRANCE, name, bytes, Some(content_type));
                    state.trimmer = Some(trim);
                    return Outcome::Outline(outline);
                }
                Err(FileError::TooLarge) => state.file_error = Some(too_large(MAX_SOURCE_BYTES)),
                Err(FileError::Unsupported) => {
                    state.file_error = Some(UNSUPPORTED_AUDIO_FILE.to_owned());
                }
                Err(FileError::Io(message)) => state.file_error = Some(message),
            }
        }
        Message::Trimmer(message) => {
            let Some(trim) = &mut state.trimmer else {
                return Outcome::None;
            };
            match trimmer::update(trim, message) {
                trimmer::Outcome::None => {}
                trimmer::Outcome::Outline(request) => return Outcome::Outline(request),
                trimmer::Outcome::Trim(request) => return Outcome::Trim(request),
                trimmer::Outcome::Action(action) => return Outcome::Action(action),
                trimmer::Outcome::Cancel => state.trimmer = None,
                trimmer::Outcome::Done(bytes) => {
                    state.trimmer = None;
                    state.send(Change::Save, app);
                    return Outcome::Action(UserAction::UploadEntranceSound {
                        name: std::mem::take(&mut state.upload_name),
                        bytes,
                        select_for: current_scope(app, state),
                    });
                }
            }
        }
        Message::Delete(sound_id) => {
            if settings.library.iter().any(|row| row.id == sound_id) {
                state.confirm = Some(sound_id);
            }
        }
        Message::ConfirmDelete => {
            if let Some(sound_id) = state.confirm.take() {
                state.send(Change::Remove, app);
                return Outcome::Action(UserAction::DeleteEntranceSound(sound_id));
            }
        }
        Message::CancelDelete => state.confirm = None,
    }
    Outcome::None
}

/// `ENTRANCE_SOUND_TOO_LARGE_DESCRIPTOR`.
fn too_large(limit: usize) -> String {
    format!(
        "Entrance sound files must be {} or less.",
        trimmer::size_limit(limit)
    )
}

/// What a scope tile shows on its left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TileIcon {
    Global,
    Guilds,
    Dms,
    /// The guild's icon (`None`: it has none) and its acronym, drawn until it has loaded.
    Guild {
        image: Option<MediaImage>,
        acronym: String,
    },
}

/// One scope the user can choose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub scope: EntranceSoundScope,
    pub label: String,
    pub description: String,
    pub icon: TileIcon,
    pub selected: bool,
}

/// The sound that plays in the chosen scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundCard {
    pub sound_id: Snowflake,
    pub name: String,
    pub duration: String,
    /// "Set here" or "Inherited".
    pub badge: &'static str,
    /// "Inherited from {label}" when it is not the scope's own.
    pub inherited_from: Option<String>,
}

/// One sound of the library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryRow {
    pub id: Snowflake,
    pub name: String,
    /// The duration, with " · Active here" for the scope's own selection.
    pub detail: String,
}

/// The line said after a change (the original's toast or error modal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusMessage {
    pub text: String,
    pub detail: Option<String>,
    pub error: bool,
}

/// What the section shows.
#[derive(Clone, Debug, PartialEq)]
pub struct EntranceSectionModel {
    /// The instance lets users choose their own sounds.
    pub enabled: bool,
    /// Without: the only thing said.
    pub notice: Option<&'static str>,
    pub scope: EntranceSoundScope,
    pub scope_hint: String,
    /// All communities and DMs, all communities, DMs, the current guild.
    pub tiles: Vec<Tile>,
    /// The other guilds, compact.
    pub community_overrides: Vec<Tile>,
    /// "None", then the library's sounds with their durations.
    pub choices: Vec<Choice<Option<Snowflake>>>,
    /// The scope's own selection.
    pub selected: Option<Snowflake>,
    /// `None`: "No entrance sound set here".
    pub card: Option<SoundCard>,
    pub can_upload: bool,
    /// Why "Upload new" does nothing: the library is full.
    pub upload_blocked: Option<String>,
    /// "Library: {count} of {max}".
    pub library_count: String,
    /// Newest first.
    pub library: Vec<LibraryRow>,
    /// A preview plays: the preview buttons wait.
    pub previewing: bool,
    pub message: Option<StatusMessage>,
    /// The confirmation before a sound is deleted.
    pub confirm: Option<confirm::Confirm>,
    /// The trimmer of the file being uploaded.
    pub trimmer: Option<trimmer::TrimmerModel>,
}

/// Computes the section from the store and the section's own state.
#[must_use]
pub fn model(app: &App, state: &EntranceViewState) -> EntranceSectionModel {
    let scope = current_scope(app, state);
    let settings = entrance_settings(app, &scope, current_guild(app));
    let library = &app.voice.entrance_library;
    let file_message = state.file_error.as_ref().map(|detail| StatusMessage {
        text: INVALID_AUDIO_FILE.to_owned(),
        detail: Some(detail.clone()),
        error: true,
    });
    let message = file_message.or_else(|| {
        let sent = state.sent.as_ref()?;
        if library.pending.is_some() {
            return None;
        }
        let refused = library.error.is_some() && library.error != sent.error_before;
        if !sent.seen_pending && !refused {
            return None;
        }
        Some(status_message(sent.change, library.error.as_ref()))
    });
    let previewing = app.voice.soundboard.previewing;
    let trimmer = state
        .trimmer
        .as_ref()
        .map(|trim| trimmer::model(trim, previewing));
    if !settings.enabled {
        return EntranceSectionModel {
            enabled: false,
            notice: Some(NOT_ENABLED),
            scope,
            scope_hint: String::new(),
            tiles: Vec::new(),
            community_overrides: Vec::new(),
            choices: Vec::new(),
            selected: None,
            card: None,
            can_upload: false,
            upload_blocked: None,
            library_count: String::new(),
            library: Vec::new(),
            previewing,
            message: None,
            confirm: None,
            trimmer: None,
        };
    }
    let tile = |scope_tile: &ScopeTile| tile(app, scope_tile, &scope);
    let confirm = state.confirm.and_then(|sound_id| {
        let row = settings.library.iter().find(|row| row.id == sound_id)?;
        Some(confirm::Confirm {
            title: DELETE_FROM_LIBRARY.to_owned(),
            body: format!(
                "Delete {} from your library? It stops playing wherever it is selected.",
                row.name
            ),
            confirm: confirm::DELETE.to_owned(),
            cancel: confirm::CANCEL.to_owned(),
            danger: true,
        })
    });
    let EntranceSettingsModel {
        library: rows,
        count,
        max,
        library_full,
        selected,
        resolved,
        inherited_from,
        tiles,
        community_overrides,
        ..
    } = settings;
    let mut choices = vec![Choice::new(None, NONE)];
    choices.extend(rows.iter().map(|row| {
        Choice::new(
            Some(row.id),
            format!("{} ({})", row.name, duration_label(row.duration)),
        )
    }));
    let card = resolved.map(|resolved| SoundCard {
        sound_id: resolved.sound_id,
        name: resolved.name,
        duration: duration_label(resolved.duration),
        badge: if selected.is_some() {
            SET_HERE
        } else {
            INHERITED
        },
        inherited_from: inherited_from
            .map(|from| format!("Inherited from {}", scope_label(app, &from))),
    });
    EntranceSectionModel {
        enabled: true,
        notice: None,
        scope_hint: scope_hint(&scope),
        tiles: tiles.iter().map(tile).collect(),
        community_overrides: community_overrides.iter().map(tile).collect(),
        scope,
        choices,
        selected,
        card,
        can_upload: !library_full,
        upload_blocked: library_full.then(library_full_message),
        library_count: format!("Library: {count} of {max}"),
        library: rows
            .into_iter()
            .map(|row| LibraryRow {
                id: row.id,
                name: row.name,
                detail: if row.active_here {
                    format!("{} · {ACTIVE_HERE}", duration_label(row.duration))
                } else {
                    duration_label(row.duration)
                },
            })
            .collect(),
        previewing,
        message,
        confirm,
        trimmer,
    }
}

fn library_full_message() -> String {
    library_full()
}

/// The tile of `scope_tile`, selected when it is `chosen`.
fn tile(app: &App, scope_tile: &ScopeTile, chosen: &EntranceSoundScope) -> Tile {
    let scope = scope_tile.scope;
    let icon = match scope {
        EntranceSoundScope::Global => TileIcon::Global,
        EntranceSoundScope::Guilds => TileIcon::Guilds,
        EntranceSoundScope::Dms => TileIcon::Dms,
        EntranceSoundScope::Guild(guild_id) => TileIcon::Guild {
            image: crate::screens::main::soundboard::endpoints(app).and_then(|endpoints| {
                flaxative_core::guild_icon(endpoints, guild_id, scope_tile.guild_icon.as_deref())
            }),
            acronym: crate::screens::main::acronym(
                scope_tile
                    .guild_name
                    .as_deref()
                    .unwrap_or(UNKNOWN_COMMUNITY),
            ),
        },
    };
    Tile {
        label: scope_label(app, &scope),
        description: scope_description(&scope).to_owned(),
        icon,
        selected: scope == *chosen,
        scope,
    }
}

/// The line after a change: saved or removed, or why not (`useEntranceSound`'s toasts and
/// error modals).
fn status_message(change: Change, error: Option<&EntranceError>) -> StatusMessage {
    let Some(error) = error else {
        return StatusMessage {
            text: match change {
                Change::Save => SAVED,
                Change::Remove => REMOVED,
            }
            .to_owned(),
            detail: None,
            error: false,
        };
    };
    let detail = match error {
        EntranceError::NotEnabled => NOT_ENABLED.to_owned(),
        EntranceError::LibraryFull => library_full(),
        EntranceError::TooLarge => too_large(ENTRANCE_SOUND_MAX_BYTES),
        EntranceError::InvalidFormat => UNSUPPORTED_AUDIO_FILE.to_owned(),
        _ => TRY_AGAIN.to_owned(),
    };
    StatusMessage {
        text: match change {
            Change::Save => COULD_NOT_SAVE,
            Change::Remove => COULD_NOT_REMOVE,
        }
        .to_owned(),
        detail: Some(detail),
        error: true,
    }
}

// Drawing. Sizes from `EntranceSoundSection.module.css`.

/// `.scopeIconWrap`, `.scopeAvatar { 1.75rem }`; compact `1.5rem`.
const SCOPE_ICON: f32 = 28.0;
const SCOPE_ICON_COMPACT: f32 = 24.0;
/// `.scopeTileLabel`, `.scopeHint { font-size: 0.8125rem }`.
const SMALL: f32 = 13.0;
/// `.scopeTileDescription`, `.scopeBadge`, `.communityScopeTitle { 0.75rem }`.
const TINY: f32 = 12.0;
/// "Upload new" with the button's padding.
const UPLOAD_WIDTH: f32 = 104.0;
/// `.previewButton { 2rem }`.
const PREVIEW_BUTTON: f32 = 32.0;

/// `--entrance-sound-surface` and `--entrance-sound-panel`.
fn surface(theme: &Theme) -> Color {
    theme.colors().background_tertiary
}

fn panel(theme: &Theme) -> Color {
    theme.colors().background_secondary_alt
}

/// A bordered box (`.scopeSection`, `.scopeTileGrid`, `.soundCard`).
fn boxed<'a>(
    content: impl Into<Element<'a, Message>>,
    padding: f32,
    background: fn(&Theme) -> Color,
) -> Element<'a, Message> {
    container(content)
        .padding(padding)
        .width(Fill)
        .style(move |theme: &Theme| container::Style {
            background: Some(background(theme).into()),
            border: border::rounded(8.0)
                .width(1.0)
                .color(theme.colors().background_modifier_accent),
            ..container::Style::default()
        })
        .into()
}

/// Draws "Entrance sound"; `images` holds the guild icons the main screen loaded.
pub fn view<'a>(model: &EntranceSectionModel, images: Option<&Images>) -> Element<'a, Message> {
    if let Some(notice) = model.notice {
        return section(
            TITLE,
            None,
            Some(
                text(notice)
                    .size(SMALL)
                    .line_height(Pixels(20.0))
                    .style(palette::text::secondary)
                    .into(),
            ),
        );
    }
    let spacing = DARK.spacing;
    let mut content = Column::new().spacing(10.0).push(scopes(model, images));
    content = content.push(control_row(
        SOUND_FOR_THIS_SCOPE,
        None,
        dropdown(&model.choices, &model.selected, 260.0, Message::SetSound),
    ));
    content = content.push(match &model.card {
        Some(card) => sound_card(card, model.previewing),
        None => boxed(
            text(NO_SOUND_SET_HERE)
                .size(SMALL)
                .font(FONT_SANS_MEDIUM)
                .style(palette::text::secondary),
            10.0,
            panel,
        ),
    });
    // `.actionButton { align-self: flex-start }`: as wide as its label.
    let upload = crate::widgets::button::primary(UPLOAD_NEW)
        .width(UPLOAD_WIDTH)
        .on_press_maybe(model.can_upload.then_some(Message::Upload));
    content = content.push(
        row![
            upload,
            text(model.library_count.clone())
                .size(SMALL)
                .style(palette::text::secondary),
        ]
        .spacing(spacing.s3)
        .align_y(Center),
    );
    if let Some(blocked) = &model.upload_blocked {
        content = content.push(
            text(blocked.clone())
                .size(SMALL)
                .style(palette::text::secondary),
        );
    }
    if let Some(message) = &model.message {
        let mut line = column![
            text(message.text.clone())
                .size(SMALL)
                .font(FONT_SANS_MEDIUM)
                .style(if message.error {
                    palette::text::danger
                } else {
                    palette::text::secondary
                })
        ];
        if let Some(detail) = &message.detail {
            line = line.push(
                text(detail.clone())
                    .size(SMALL)
                    .style(palette::text::secondary),
            );
        }
        content = content.push(line.spacing(2.0));
    }
    if !model.library.is_empty() {
        content = content.push(
            Column::with_children(
                model
                    .library
                    .iter()
                    .map(|row| library_row(row, model.previewing)),
            )
            .spacing(6.0),
        );
    }
    section(TITLE, None, Some(content.into()))
}

/// "Applies to": the hint, the tiles and the community overrides.
fn scopes<'a>(model: &EntranceSectionModel, images: Option<&Images>) -> Element<'a, Message> {
    let header = column![
        text(APPLIES_TO).size(SMALL).font(FONT_SANS_SEMIBOLD),
        text(model.scope_hint.clone())
            .size(SMALL)
            .line_height(Pixels(20.0))
            .style(palette::text::secondary),
    ]
    .spacing(3.0);
    let grid = |tiles: &[Tile], compact: bool| {
        boxed(
            Column::with_children(tiles.iter().map(|tile| scope_tile(tile, compact, images)))
                .spacing(2.0),
            4.0,
            panel,
        )
    };
    let mut content = column![header, grid(&model.tiles, false)].spacing(8.0);
    if !model.community_overrides.is_empty() {
        content = content.push(
            column![
                text(COMMUNITY_OVERRIDES)
                    .size(TINY)
                    .font(FONT_SANS_SEMIBOLD)
                    .style(palette::text::secondary),
                grid(&model.community_overrides, true),
            ]
            .spacing(6.0),
        );
    }
    boxed(content, 10.0, surface)
}

/// `ScopeTileButton`.
fn scope_tile<'a>(tile: &Tile, compact: bool, images: Option<&Images>) -> Element<'a, Message> {
    let size = if compact {
        SCOPE_ICON_COMPACT
    } else {
        SCOPE_ICON
    };
    let artwork = scope_artwork(&tile.icon, tile.selected, size, images);
    let mut label = column![
        text(tile.label.clone())
            .size(SMALL)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_MEDIUM)
    ]
    .spacing(1.0)
    .width(Fill);
    if !compact {
        label = label.push(
            text(tile.description.clone())
                .size(TINY)
                .line_height(Pixels(17.0))
                .style(palette::text::secondary),
        );
    }
    let check: Element<'a, Message> = if tile.selected {
        let check_size = if compact { 14.0 } else { 16.0 };
        container(
            svg(icons::svg(IconName::Check))
                .width(check_size * 0.75)
                .height(check_size * 0.75)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().background_primary),
                }),
        )
        .width(check_size)
        .height(check_size)
        .center(check_size)
        .style(move |theme: &Theme| container::Style {
            background: Some(theme.colors().text_primary.into()),
            border: border::rounded(check_size / 2.0),
            ..container::Style::default()
        })
        .into()
    } else {
        space().width(16.0).into()
    };
    let selected = tile.selected;
    button(row![artwork, label, check].spacing(8.0).align_y(Center))
        .width(Fill)
        .padding(if compact {
            Padding::from([6.0, 8.0])
        } else {
            Padding::from([7.0, 8.0])
        })
        .on_press(Message::SelectScope(tile.scope))
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let background = if selected {
                Some(colors.background_modifier_selected.into())
            } else if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                Some(colors.background_modifier_hover.into())
            } else {
                None
            };
            button::Style {
                background,
                text_color: colors.text_primary,
                border: border::rounded(6.0),
                ..button::Style::default()
            }
        })
        .into()
}

/// `ScopeArtwork`: the scope's icon in a box, or the guild's picture or acronym in a circle.
fn scope_artwork<'a>(
    icon: &TileIcon,
    selected: bool,
    size: f32,
    images: Option<&Images>,
) -> Element<'a, Message> {
    let glyph = match icon {
        TileIcon::Global => IconName::GlobeBold,
        TileIcon::Guilds => IconName::UsersBold,
        TileIcon::Dms => IconName::ChatCircleBold,
        TileIcon::Guild { image, acronym } => {
            let loaded = image
                .as_ref()
                .and_then(|image| images.and_then(|images| images.get(&image.still)));
            if let Some(handle) = loaded {
                return iced::widget::image(handle.clone())
                    .width(size)
                    .height(size)
                    .content_fit(ContentFit::Cover)
                    .border_radius(crate::theme::view_corner(size / 2.0))
                    .into();
            }
            return container(
                text(acronym.clone())
                    .size(size * 0.4)
                    .font(FONT_SANS_SEMIBOLD)
                    .wrapping(text::Wrapping::None),
            )
            .width(size)
            .height(size)
            .center(size)
            .style(move |theme: &Theme| container::Style {
                background: Some(theme.colors().background_header_secondary.into()),
                text_color: Some(Color::WHITE),
                border: border::rounded(size / 2.0)
                    .width(1.0)
                    .color(theme.colors().background_modifier_accent),
                ..container::Style::default()
            })
            .into();
        }
    };
    let glyph_size = if size < SCOPE_ICON { 16.0 } else { 18.0 };
    container(
        svg(icons::svg(glyph))
            .width(glyph_size)
            .height(glyph_size)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(if selected {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            }),
    )
    .width(size)
    .height(size)
    .center(size)
    .style(move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(
                if selected {
                    colors.background_modifier_selected
                } else {
                    surface(theme)
                }
                .into(),
            ),
            border: border::rounded(6.0)
                .width(1.0)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    })
    .into()
}

/// `.previewButton`: the speaker, disabled while a preview plays.
fn preview_button<'a>(sound_id: Snowflake, previewing: bool) -> Element<'a, Message> {
    let glyph = svg(icons::svg(IconName::SpeakerHigh))
        .width(18.0)
        .height(18.0)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_secondary),
        });
    let button = button(container(glyph).center(Fill))
        .width(PREVIEW_BUTTON)
        .height(PREVIEW_BUTTON)
        .padding(0)
        .on_press_maybe((!previewing).then_some(Message::Preview(sound_id)))
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            let background = match status {
                button::Status::Hovered | button::Status::Pressed => {
                    colors.background_modifier_hover
                }
                _ => surface(theme),
            };
            button::Style {
                background: Some(background.into()),
                text_color: colors.text_secondary,
                border: border::rounded(6.0)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..button::Style::default()
            }
        });
    iced::widget::tooltip(
        button,
        container(text(PREVIEW_SOUND).size(TINY))
            .padding([4.0, 8.0])
            .style(palette::container::primary),
        iced::widget::tooltip::Position::Top,
    )
    .into()
}

/// A sound's name over its detail line.
fn sound_info<'a>(name: &str, detail: &str) -> Element<'a, Message> {
    column![
        text(name.to_owned())
            .size(SMALL)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_MEDIUM),
        text(detail.to_owned())
            .size(TINY)
            .style(palette::text::secondary),
    ]
    .spacing(1.0)
    .width(Fill)
    .into()
}

/// The resolved sound: preview, name and duration, the badge and where it comes from.
fn sound_card<'a>(card: &SoundCard, previewing: bool) -> Element<'a, Message> {
    let direct = card.badge == SET_HERE;
    let badge = container(text(card.badge).size(TINY).font(FONT_SANS_SEMIBOLD))
        .padding([3.0, 8.0])
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: direct.then(|| colors.background_modifier_selected.into()),
                text_color: Some(if direct {
                    colors.text_primary
                } else {
                    colors.text_primary_muted
                }),
                border: border::rounded(999.0)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        });
    let mut status = row![badge].spacing(6.0).align_y(Center);
    if let Some(from) = &card.inherited_from {
        status = status.push(
            text(from.clone())
                .size(SMALL)
                .style(palette::text::secondary),
        );
    }
    boxed(
        row![
            preview_button(card.sound_id, previewing),
            sound_info(&card.name, &card.duration),
            status,
        ]
        .spacing(10.0)
        .align_y(Center),
        10.0,
        panel,
    )
}

/// A library row: preview, name and duration, "Delete from library".
fn library_row<'a>(row: &LibraryRow, previewing: bool) -> Element<'a, Message> {
    let delete = button(
        container(
            svg(icons::svg(IconName::Trash))
                .width(16.0)
                .height(16.0)
                .style(palette::svg::icon),
        )
        .center(Fill),
    )
    .width(PREVIEW_BUTTON)
    .height(PREVIEW_BUTTON)
    .padding(0)
    .on_press(Message::Delete(row.id))
    .style(palette::button::ghost);
    let delete = iced::widget::tooltip(
        delete,
        container(text(DELETE_FROM_LIBRARY).size(TINY))
            .padding([4.0, 8.0])
            .style(palette::container::primary),
        iced::widget::tooltip::Position::Top,
    );
    boxed(
        row![
            preview_button(row.id, previewing),
            sound_info(&row.name, &row.detail),
            delete,
        ]
        .spacing(10.0)
        .align_y(Center),
        10.0,
        panel,
    )
}

/// `screen` with the section's open dialog over it, dimmed: the delete confirmation or the
/// trimmer. `wrap` turns the section's messages into the screen's.
pub fn dialog_over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    model: &EntranceSectionModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let (dialog, dismiss): (Element<'a, Message>, Message) = if let Some(dialog) = &model.confirm {
        (
            confirm::view(dialog, Message::ConfirmDelete, Message::CancelDelete),
            Message::CancelDelete,
        )
    } else if let Some(trim) = &model.trimmer {
        (
            trimmer::view(trim).map(Message::Trimmer),
            Message::Trimmer(trimmer::Message::Cancel),
        )
    } else {
        return screen;
    };
    let backdrop = container(space()).width(Fill).height(Fill);
    let backdrop = iced::widget::mouse_area(backdrop.style(crate::widgets::modal::backdrop_style))
        .on_press(wrap(dismiss));
    let dialog = iced::widget::opaque(dialog.map(wrap));
    stack![screen, backdrop, container(dialog).center(Fill)].into()
}
