//! Settings → Privacy & safety → Game activity (Game activity plan, Task 13; spec §9.2):
//! whether Flaxative looks for the games the user runs, what others see of them, the games
//! of this session, the hidden and the added ones, and the stream button. There is no
//! original to copy (the web app has no game activity), so every string here is new; the
//! rows are the page's existing ones (switch, dropdown, button), as the overlay section's.
//!
//! - "Detect the games I run", with its description; off (the default) means no scan at
//!   all. While detection is unavailable (spec §6.5) the reason is under it and the switch
//!   cannot be turned on (only off), unless the detector failed: turning it off and on
//!   again retries.
//! - "Show what I'm playing to others" and "Show how long I've been playing": disabled on a
//!   server without the capability (`Session::presence_activities`), under the note that
//!   says so (spec §5.3). On a server with game icons (`Session::game_icons`), the share
//!   switch's help also says that Steam games tell the server which game they are, for their
//!   icon (game icons spec §7.6); there is no switch of its own.
//! - "Now": the game detected and how long it has been played, or "No game detected".
//! - "Games": every game seen this session and every hidden or added one, with its source,
//!   a "Show as activity" switch and, for added ones, "Remove". "Add a game" opens
//!   [`add_game`](crate::screens::main::modals::add_game).
//! - "Stream button" and "Stream with" (spec §10).
//! - "People using the web app don't see game activity yet."
//!
//! Every control but the main switch is disabled while detection is off; [`update`] drops
//! what a disabled control sends. There is no choice of the custom status: the game is
//! never written there (spec §5, Appendix A).
//!
//! Nothing here names a game in a `Debug` (spec §9.4): the rows and the "Now" line print
//! their kind only.

use std::fmt;

use flaxative_core::games::{
    GameKey, GamesAction, GamesAvailability, GamesSettingChange, GamesSettings, QuickShareProfile,
    Reason, Source, detecting,
};
use flaxative_core::{App, UserAction};
use iced::widget::{Column, button, row, text, toggler};
use iced::{Center, Pixels};

use super::voice_video::control_row;
use super::voice_video::overlay::{labelled_dropdown, note, switch};
use super::{BODY_LINE_HEIGHT, BODY_SIZE, Choice, body_text, section};
use crate::Element;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{DARK, Theme, palette};

/// The section's heading, as the settings skeleton names it.
pub const TITLE: &str = "Game activity";
/// The main switch.
pub const DETECT_LABEL: &str = "Detect the games I run";
/// Its description.
pub const DETECT_DESCRIPTION: &str = flaxative_core::product_text!("", " looks at the programs you are running on this \
     computer to see whether one is a game. Nothing leaves this computer unless the next \
     switch is on.");
/// "Show what I'm playing to others".
pub const SHARE_LABEL: &str = "Show what I'm playing to others";
/// Its help.
pub const SHARE_DESCRIPTION: &str =
    "Others see 'Playing <game>' and since when. Nothing else is sent.";
/// Its help on a server with game icons (game icons spec §7.6, §5.4): a Steam game also
/// sends its app id there, so that its icon can be shown.
pub const SHARE_DESCRIPTION_ICONS: &str = flaxative_core::product_text!("Others see 'Playing <game>' and since when. For \
     Steam games, ", " also tells the server which Steam game it is, so its icon can be \
     shown. Nothing else is sent.");
/// The note on a server without the capability (spec §5.3).
pub const UNSUPPORTED_NOTE: &str = "This server does not support game activity. Games are \
     still detected for the stream button and the overlay.";
/// "Show how long I've been playing".
pub const ELAPSED_LABEL: &str = "Show how long I've been playing";
/// "Now".
pub const NOW_LABEL: &str = "Now";
/// "Now" without a game.
pub const NO_GAME: &str = "No game detected";
/// "Games".
pub const GAMES_LABEL: &str = "Games";
/// "Games" while the list is empty.
pub const NO_GAMES: &str = "Games you play or add appear here.";
/// The switch of a game's row.
pub const SHOW_AS_ACTIVITY: &str = "Show as activity";
/// The button of an added game's row.
pub const REMOVE: &str = "Remove";
/// "Add a game".
pub const ADD_GAME: &str = "Add a game";
/// "Stream button".
pub const STREAM_BUTTON_LABEL: &str = "Stream button";
/// Its description.
pub const STREAM_BUTTON_DESCRIPTION: &str = "Offer 'Stream <game>' while I'm in a voice channel";
/// "Stream with".
pub const STREAM_WITH_LABEL: &str = "Stream with";
/// "Stream with"'s entries.
pub const GAMING_PRESET: &str = "Gaming preset";
pub const CURRENT_SETTINGS: &str = "My current stream settings";
/// The help text at the end of the section.
pub const WEB_HELP: &str = "People using the web app don't see game activity yet.";

/// "Stream with"'s width: its longer entry fits.
const DROPDOWN_WIDTH: f32 = 240.0;

/// What the user did in the section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A switch or "Stream with" changed (the main switch included).
    Set(GamesSettingChange),
    /// A game's "Show as activity" switch.
    Show(GameKey, bool),
    /// "Remove" on an added game.
    Remove(GameKey),
    /// "Add a game".
    AddGame,
}

/// A game of the "Games" list. Its `Debug` names nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct GameRow {
    pub key: GameKey,
    /// The name shown: the detected one, the one the user typed, or for a hidden game not
    /// seen this session, what its key says.
    pub name: String,
    /// "Steam" or "Added".
    pub source: &'static str,
    /// "Show as activity": the game is not hidden.
    pub shown: bool,
    /// It is an added game: "Remove".
    pub removable: bool,
}

impl fmt::Debug for GameRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GameRow")
            .field("source", &self.source)
            .field("shown", &self.shown)
            .field("removable", &self.removable)
            .finish_non_exhaustive()
    }
}

/// The "Now" line: the game detected and how long it has been played (`None`: "No game
/// detected"). Its `Debug` names no game.
#[derive(Clone, PartialEq, Eq)]
pub struct NowLine {
    pub name: Option<String>,
    /// `0:42`, `25:07`, `1:25:07`, as the own activity line counts it.
    pub elapsed: Option<String>,
}

impl fmt::Debug for NowLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NowLine")
            .field("game", &self.name.is_some())
            .finish_non_exhaustive()
    }
}

/// What the section shows.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the section's switches and states, one field each"
)]
pub struct GameActivityModel {
    pub title: &'static str,
    /// "Detect the games I run".
    pub detect: bool,
    /// The main switch can be flipped: always to turn it off; to turn it on unless
    /// detection is unavailable for good in this run.
    pub detect_enabled: bool,
    /// Why detection is not available (spec §6.5).
    pub notice: Option<&'static str>,
    /// The controls that need detection can be used: it is on.
    pub controls_enabled: bool,
    /// The server has the capability.
    pub supported: bool,
    /// "Show what I'm playing to others".
    pub share: bool,
    pub share_enabled: bool,
    /// Its help: [`SHARE_DESCRIPTION_ICONS`] on a server with game icons
    /// (`Session::game_icons`), else [`SHARE_DESCRIPTION`].
    pub share_description: &'static str,
    /// The note of a server without the capability.
    pub unsupported_note: Option<&'static str>,
    /// "Show how long I've been playing".
    pub show_elapsed: bool,
    pub elapsed_enabled: bool,
    /// "Now", while detection is on.
    pub now: Option<NowLine>,
    /// "Games".
    pub games: Vec<GameRow>,
    /// "Add a game" can be pressed.
    pub add_enabled: bool,
    /// "Stream button".
    pub quick_share: bool,
    /// "Stream with".
    pub profiles: Vec<Choice<QuickShareProfile>>,
    pub profile: QuickShareProfile,
    pub profile_enabled: bool,
}

/// The label of a "Stream with" entry.
#[must_use]
pub const fn profile_label(profile: QuickShareProfile) -> &'static str {
    match profile {
        QuickShareProfile::Gaming => GAMING_PRESET,
        QuickShareProfile::Current => CURRENT_SETTINGS,
    }
}

/// The label of a game's source.
#[must_use]
pub const fn source_label(source: Source) -> &'static str {
    match source {
        Source::Steam => "Steam",
        Source::Added => "Added",
    }
}

/// Computes the section from the store.
#[must_use]
pub fn model(app: &App) -> GameActivityModel {
    let stored = app
        .machine
        .settings
        .as_ref()
        .map(|settings| &*settings.games);
    let settings = stored.cloned().unwrap_or_default();
    let detect = detecting(stored);
    let supported = app.session.presence_activities;
    let reason = match app.machine.games.availability {
        GamesAvailability::Unavailable(reason) => Some(reason),
        GamesAvailability::Unknown | GamesAvailability::Ready => None,
    };
    // A detector that failed is retried by turning the switch off and on; the other
    // reasons hold for the whole run.
    let blocked = reason.is_some_and(|reason| reason != Reason::Failed);
    let share_enabled = detect && supported;
    GameActivityModel {
        title: TITLE,
        detect,
        detect_enabled: detect || !blocked,
        notice: reason.map(Reason::sentence),
        controls_enabled: detect,
        supported,
        share: settings.share,
        share_enabled,
        share_description: if app.session.game_icons {
            SHARE_DESCRIPTION_ICONS
        } else {
            SHARE_DESCRIPTION
        },
        unsupported_note: (!supported).then_some(UNSUPPORTED_NOTE),
        show_elapsed: settings.show_elapsed,
        elapsed_enabled: share_enabled && settings.share,
        now: detect.then(|| now_line(app)),
        games: rows(app, &settings),
        add_enabled: detect && reason.is_none(),
        quick_share: settings.quick_share,
        profiles: QuickShareProfile::ALL
            .into_iter()
            .map(|profile| Choice::new(profile, profile_label(profile)))
            .collect(),
        profile: settings.quick_share_profile,
        profile_enabled: detect && settings.quick_share,
    }
}

/// "Now": the own activity, as the user area's line shows it.
fn now_line(app: &App) -> NowLine {
    let now = app.notif_settings.now();
    match flaxative_core::presence::own_activity(app, now) {
        Some(own) => {
            let played_ms = i64::try_from(own.played_secs.saturating_mul(1000)).unwrap_or(0);
            let started = fluxer_proto::Timestamp::from_unix_millis(
                now.unix_millis().saturating_sub(played_ms),
            )
            .unwrap_or(now);
            NowLine {
                name: Some(own.name),
                elapsed: Some(flaxative_core::presence::elapsed_label(started, now)),
            }
        }
        None => NowLine {
            name: None,
            elapsed: None,
        },
    }
}

/// "Games": the games seen this session in the order first seen, then the added ones not
/// seen, then the hidden ones neither seen nor added.
fn rows(app: &App, settings: &GamesSettings) -> Vec<GameRow> {
    let removable = |key: &GameKey| settings.added.iter().any(|added| added.key() == *key);
    let mut rows: Vec<GameRow> = Vec::new();
    for seen in &app.machine.games.session_seen {
        rows.push(GameRow {
            key: seen.key.clone(),
            name: seen.name.clone(),
            source: source_label(seen.source),
            shown: !settings.is_hidden(&seen.key),
            removable: removable(&seen.key),
        });
    }
    for added in &settings.added {
        let key = added.key();
        if rows.iter().any(|row| row.key == key) {
            continue;
        }
        rows.push(GameRow {
            shown: !settings.is_hidden(&key),
            key,
            name: added.name.clone(),
            source: source_label(Source::Added),
            removable: true,
        });
    }
    for key in &settings.hidden {
        if rows.iter().any(|row| row.key == *key) {
            continue;
        }
        // Only the key is stored for a hidden game: no history of names is kept.
        let (name, source) = match key {
            GameKey::Steam(id) => (format!("Steam app {id}"), Source::Steam),
            GameKey::Exe(exe) => (exe.clone(), Source::Added),
        };
        rows.push(GameRow {
            key: key.clone(),
            name,
            source: source_label(source),
            shown: false,
            removable: removable(key),
        });
    }
    rows
}

/// The store's action for `message`: none for a control that is disabled.
#[must_use]
pub fn update(message: Message, app: &App) -> Option<UserAction> {
    let model = model(app);
    let action = match message {
        Message::Set(change) => {
            let allowed = match change {
                GamesSettingChange::Detect(on) => model.detect_enabled && (model.detect || on),
                GamesSettingChange::Share(_) => model.share_enabled,
                GamesSettingChange::ShowElapsed(_) => model.elapsed_enabled,
                GamesSettingChange::QuickShare(_) => model.controls_enabled,
                GamesSettingChange::QuickShareProfile(_) => model.profile_enabled,
                // The notice's, answered in the status popout.
                GamesSettingChange::NoticeSeen(_) => false,
            };
            if !allowed {
                return None;
            }
            GamesAction::Set(change)
        }
        Message::Show(key, show) => {
            if !model.controls_enabled {
                return None;
            }
            if show {
                GamesAction::Unhide(key)
            } else {
                GamesAction::Hide(key)
            }
        }
        Message::Remove(key) => {
            let listed = model
                .games
                .iter()
                .any(|row| row.removable && row.key == key);
            if !model.controls_enabled || !listed {
                return None;
            }
            GamesAction::Remove(key)
        }
        Message::AddGame => {
            if !model.add_enabled {
                return None;
            }
            GamesAction::OpenAddDialog
        }
    };
    Some(UserAction::Games(action))
}

/// Draws the section.
pub fn view<'a>(model: &GameActivityModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let on = model.controls_enabled;
    let set = |change: fn(bool) -> GamesSettingChange| move |value| Message::Set(change(value));

    let main = toggler(model.detect)
        .size(20)
        .on_toggle_maybe(
            model
                .detect_enabled
                .then_some(|value| Message::Set(GamesSettingChange::Detect(value))),
        )
        .style(palette::toggler::form);
    let mut group = Column::new()
        .spacing(spacing.s3)
        .push(control_row(
            DETECT_LABEL,
            Some(DETECT_DESCRIPTION),
            main.into(),
        ))
        .push(model.notice.map(note))
        .push(switch(
            SHARE_LABEL,
            Some(model.share_description),
            model.share,
            model.share_enabled,
            set(GamesSettingChange::Share),
        ))
        .push(model.unsupported_note.map(note))
        .push(switch(
            ELAPSED_LABEL,
            None,
            model.show_elapsed,
            model.elapsed_enabled,
            set(GamesSettingChange::ShowElapsed),
        ));
    if let Some(now) = &model.now {
        group = group.push(control_row(NOW_LABEL, None, now_view(now)));
    }
    group = group.push(games_view(model));
    group = group
        .push(
            button(text(ADD_GAME).size(BODY_SIZE))
                .on_press_maybe(model.add_enabled.then_some(Message::AddGame))
                .style(palette::button::secondary),
        )
        .push(switch(
            STREAM_BUTTON_LABEL,
            Some(STREAM_BUTTON_DESCRIPTION),
            model.quick_share,
            on,
            set(GamesSettingChange::QuickShare),
        ))
        .push(labelled_dropdown(
            STREAM_WITH_LABEL,
            &model.profiles,
            &model.profile,
            DROPDOWN_WIDTH,
            model.profile_enabled,
            |profile| Message::Set(GamesSettingChange::QuickShareProfile(profile)),
        ))
        .push(body_text(WEB_HELP));
    section(TITLE, None, Some(group.into()))
}

/// "Now"'s value: the game's name and its time, or "No game detected".
fn now_view<'a>(now: &NowLine) -> Element<'a, Message> {
    let value = |content: String| {
        text(content)
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
    };
    match (&now.name, &now.elapsed) {
        (Some(name), elapsed) => row![value(name.clone())]
            .push(
                elapsed
                    .clone()
                    .map(|elapsed| value(elapsed).style(palette::text::secondary)),
            )
            .spacing(DARK.spacing.s2)
            .align_y(Center)
            .into(),
        (None, _) => value(NO_GAME.to_owned())
            .style(palette::text::secondary)
            .into(),
    }
}

/// "Games": its label, then a row per game (name over source, "Show as activity", "Remove"),
/// or a line saying where games come from.
fn games_view<'a>(model: &GameActivityModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let on = model.controls_enabled;
    let label = text(GAMES_LABEL)
        .size(BODY_SIZE)
        .line_height(Pixels(BODY_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM);
    let mut list = Column::new().spacing(spacing.s2).push(label);
    if model.games.is_empty() {
        return list.push(body_text(NO_GAMES)).into();
    }
    for game in &model.games {
        let shown_key = game.key.clone();
        let show = toggler(game.shown)
            .size(20)
            .on_toggle_maybe(on.then_some(move |value| Message::Show(shown_key.clone(), value)))
            .style(palette::toggler::form);
        let remove = game.removable.then(|| {
            button(text(REMOVE).size(BODY_SIZE))
                .on_press_maybe(on.then(|| Message::Remove(game.key.clone())))
                .style(palette::button::secondary)
        });
        let control = row![
            text(SHOW_AS_ACTIVITY)
                .size(BODY_SIZE - 1.0)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_secondary),
                }),
            show,
        ]
        .push(remove)
        .spacing(spacing.s3)
        .align_y(Center);
        list = list.push(control_row(&game.name, Some(game.source), control.into()));
    }
    list.into()
}
