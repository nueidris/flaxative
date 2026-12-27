//! The name banner and name font picker (member cosmetics plan Task 30; spec §5.8): what
//! "Edit community profile" (`modals::community_profile`) and Settings → Profile's "Name
//! style" card draw. There is no original: it follows the spec.
//!
//! ```text
//! [ (avatar) Charlie          ░░▒▒▓▓ banner ]   the live sample row, in the window's theme
//! [ (avatar) Charlie          ░░▒▒▓▓ banner ]   and in the other one
//! Name banner
//! [  None  ]
//! Instance
//! [ Aurora ] [ Dunes ]
//! Harbour                                       one section per community with banners
//! [ Harbour lights ]
//! Name font
//! ( Charlie       Default                     )
//! ( Charlie       Cosmetics Sans · OFL-1.1 · … )  the user's name in each font
//! ( Charlie       Cosmetics Serif · Unavailable )  a font the client refused
//! ```
//!
//! The sections are the store's (`selectors::cosmetics::{picker_banners, picker_fonts}`). A
//! click picks (a draft in [`State`]) and shows at once on the sample rows; nothing is sent
//! before a button: "Save" (`UserAction::SaveCosmetics` of what was picked), "Remove" (the
//! banner and the font taken off in the community) and "Use in all communities"
//! (`UserAction::CosmeticsEverywhere`). The last outcome, once this picker sent something,
//! is said in the footer, beside the buttons ([`status`]), until the next pick; a community
//! that blocks the banner says so. "Save" and "Use in all communities" are disabled while
//! they have nothing to send.
//!
//! The sample rows play the chosen banner's animation, looping, from its first frame, while
//! the picker shows, with no hover (Charles, 2026-11-27: the picker is where a look is chosen;
//! the member list plays a banner only while its row is hovered), and draw its still frame
//! under reduced motion, while the window is not focused, and until the animation has loaded.
//! The tiles stay still pictures, unmarked (no picker of the client marks animated items).
//! The sample rows draw the user's name in a font only once the font registry has loaded it:
//! a font the client refused is listed as unavailable and cannot be picked. Only the picker
//! and the member list are handed the registry (Q6: a server font is drawn on the member-list
//! name and on its preview here, nowhere else).

use std::collections::BTreeSet;
use std::time::Duration;

use flaxative_core::App;
use flaxative_core::cosmetics::CosmeticsError;
use flaxative_core::selectors::cosmetics::{
    FontOption, NAME_BANNER_FALLBACK, PickerDraft, PickerItem, PickerTitle, RowBanner, RowFont,
    WearToggle, personal_card, personal_preview, picker_banners, picker_fonts, row_banner,
    tiles_are_fallback,
};
use flaxative_core::{Auth, UserAction};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{FlagCode, Patch, SetCosmetics};
use iced::widget::text::Wrapping;
use iced::widget::{Column, Row, button, column, container, image, row, sensor, text};
use iced::{Center, Fill, Font, Length, Pixels, border};
use url::Url;

use super::media;
use crate::Element;
use crate::cosmetic_fonts::LoadedFonts;
use crate::images::{ImageState, Images};
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::palette;
use crate::widgets::button as buttons;

/// The sections' titles (spec §5.8, the plan's strings).
pub const NAME_BANNER: &str = "Name banner";
pub const NAME_FONT: &str = "Name font";
pub const INSTANCE: &str = "Instance";
/// The buttons.
pub const SAVE: &str = "Save";
pub const REMOVE: &str = "Remove";
pub const USE_IN_ALL_COMMUNITIES: &str = "Use in all communities";
/// What a font the client refused shows instead of its licence line.
pub const UNAVAILABLE: &str = "Unavailable";
/// What the last save came to (the error texts of this task).
pub const BLOCKED_SAVE: &str = "This community blocks this banner.";
pub const UNKNOWN_SAVE: &str = "That banner or font is no longer available.";
/// A 429 that named no wait ([`rate_limited_text`]).
pub const RATE_LIMITED_SAVE: &str = "You're doing that too often. Try again in a moment.";
/// A 429 whose wait is over by the time it is shown.
pub const RATE_LIMIT_OVER: &str = "You can try again now.";
pub const SAVED: &str = "Saved.";
/// "Use in all my communities" by a user in none.
pub const NO_COMMUNITIES: &str = "You are not in any community yet.";

/// A banner tile: 5:1, half the stored 320 px picture.
pub const TILE_WIDTH: f32 = 160.0;
pub const TILE_HEIGHT: f32 = 32.0;
const TILE_GAP: f32 = 8.0;
const TILE_RADIUS: f32 = 4.0;
const TILE_NAME_SIZE: f32 = 12.0;
const TILE_NAME_LINE: f32 = 16.0;
const TILE_PADDING: f32 = 4.0;
/// The selected tile's or font's border.
const SELECTED_BORDER: f32 = 2.0;
const SECTION_TITLE_SIZE: f32 = 14.0;
const SECTION_TITLE_LINE: f32 = 20.0;
const SUBTITLE_SIZE: f32 = 12.0;
const SUBTITLE_LINE: f32 = 16.0;
const SECTION_GAP: f32 = 12.0;
const ITEMS_GAP: f32 = 6.0;
const FONT_ROW_PADDING: f32 = 8.0;
const FONT_NAME_SIZE: f32 = 16.0;
const FONT_NAME_LINE: f32 = 20.0;
const SAMPLE_GAP: f32 = 8.0;
/// How near the scroll area a font row counts as in view: a few rows (each its name line and
/// padding), so the next rows' fonts are asked for before they show.
pub const FONT_ROW_ANTICIPATE: f32 = 4.0 * (FONT_NAME_LINE + 2.0 * FONT_ROW_PADDING);
/// How near the scroll area a tile counts as in view: a row of tiles (picture, name and
/// padding), so the next row is asked for before it shows.
pub const TILE_ANTICIPATE: f32 =
    TILE_HEIGHT + TILE_PADDING + TILE_NAME_LINE + 2.0 * TILE_PADDING + TILE_GAP;

/// What was last sent from this picker, whose outcome [`status`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    Save,
    Everywhere,
    /// The Profile card's "Use in all my communities" of the "Your banner" card (personal
    /// name banners): its outcome is said under that card, not in the picker's footer.
    EverywherePersonal,
}

/// The picker's draft: what was clicked and not yet saved. `None` is untouched (what the user
/// wears shows); `Some(None)` is "None" / "Default".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub banner: Option<Option<Snowflake>>,
    pub font: Option<Option<Snowflake>>,
    /// What this picker last sent, since it opened.
    pub sent: Option<Sent>,
    /// The banner tiles in or near the picker's scroll area, as their sensors last said
    /// ([`Message::TileShown`], [`Message::TileHidden`]): only their pictures are asked for
    /// ([`wanted_banners`]), so a long list stays within the decoded banners' cap (review of
    /// PR #1490). Empty before the first frame: the first tiles are asked for then.
    pub in_view: BTreeSet<Snowflake>,
    /// The font rows in or near the picker's scroll area, as their sensors last said
    /// ([`Message::FontShown`], [`Message::FontHidden`]): their fonts are asked for first
    /// ([`wanted_fonts`]), then every other font of the list, so that a long list has the rows
    /// in view in their fonts first and every row in its font in the end.
    pub fonts_in_view: BTreeSet<Snowflake>,
    /// The "Your banner" card's "Wear it here" (personal name banners, Task 8): `None`
    /// untouched (what the user chose here shows), else on or off, sent with "Save" as
    /// `personal_nameplate_id`. Only in a community, only while the card shows.
    pub personal: Option<bool>,
    /// The "Flag" choice (flag banners, #1528): `None` untouched (what the user wears shows),
    /// `Some(None)` removed, `Some(Some(code))` chosen; sent with "Save" or "Use in all
    /// communities" as `flag`. Only on a server with flag banners.
    pub flag: Option<Option<FlagCode>>,
    /// The country list, while it is open ([`super::flag_picker`]).
    pub flag_list: Option<super::flag_picker::ListState>,
    /// The community whose own choices this picker asked for for its "Flag" (once per
    /// opening; the "Your banner" card asks for them too).
    pub flag_asked: Option<Snowflake>,
    /// The flag draft "Wear it here" replaced when it was turned on (restored when it is
    /// turned off again before a save).
    pub flag_before_wear: Option<Option<Option<FlagCode>>>,
    /// What the last "Use in all communities" wore that a community may not show: what its
    /// answer's `hidden` counts (#1541).
    pub everywhere_hidden: HiddenKind,
}

/// What a "set everywhere" answer's `hidden_count` counts (the fork's rule, #1541): with a
/// personal banner, the communities that hide members' own banners; otherwise, with a banner of
/// a community, the other communities that hide banners from other communities. Instance
/// banners, fonts and flags are never counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HiddenKind {
    /// Members' own banners (the "Your banner" card and the sheet wearing it).
    #[default]
    Personal,
    /// A community's banner, shown elsewhere only where other communities' banners are.
    OtherCommunity,
}

impl State {
    /// The draft as the store's selectors read it.
    #[must_use]
    pub fn draft(&self) -> PickerDraft {
        PickerDraft {
            banner: self.banner,
            personal: self.personal,
        }
    }
}

/// What the user did in the picker.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A banner tile, `None` for "None".
    Banner(Option<Snowflake>),
    /// A font, `None` for "Default".
    Font(Option<Snowflake>),
    Save,
    Remove,
    /// "Use in all communities" (the sheet) or "Use in all my communities" (the Profile
    /// card).
    Everywhere,
    /// The tile of this banner came within [`TILE_ANTICIPATE`] of the scroll area.
    TileShown(Snowflake),
    /// The tile of this banner left it.
    TileHidden(Snowflake),
    /// The row of this font came within [`FONT_ROW_ANTICIPATE`] of the scroll area.
    FontShown(Snowflake),
    /// The row of this font left it.
    FontHidden(Snowflake),
    /// "Choose a flag…" / "Change…": the country list opens (flag banners).
    FlagOpen,
    /// "Done": the list closes.
    FlagClose,
    /// The list's search.
    FlagQuery(String),
    /// The list scrolled to this offset.
    FlagScrolled(f32),
    /// A country or region of the list.
    FlagPick(FlagCode),
    /// "Remove flag".
    FlagClear,
    /// "Save without the flag", after a save refused for the flag (`MISSING_PERMISSIONS`).
    SaveWithoutFlag,
}

/// What the user wears in a community: banner and font ids.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Worn {
    pub banner: Option<Snowflake>,
    pub font: Option<Snowflake>,
}

/// What the user wears in `guild` (nothing without one, or outside it).
#[must_use]
pub fn worn(app: &App, guild: Option<Snowflake>) -> Worn {
    let cosmetics = guild.and_then(|guild| {
        let me = app.session.user()?.id;
        app.guilds
            .by_id
            .get(&guild)?
            .members
            .get(&me)?
            .cosmetics
            .clone()
    });
    let mut worn = cosmetics.map_or_else(Worn::default, |cosmetics| Worn {
        banner: cosmetics.nameplate.as_ref().map(|plate| plate.id),
        font: cosmetics.name_font.map(|font| font.id),
    });
    // The community slot the user chose there (the fallback), as the store heard it, is the
    // tile whenever the store has heard it: the member object may lag behind a save, or show
    // the user's own banner, which is never a tile (personal name banners, Task 8; the
    // sample rows read the same answer, `selectors::cosmetics::personal_preview`).
    if let Some(guild) = guild
        && app.session.personal_nameplates
    {
        if let Some(mine) = app.cosmetics.my_guild.get(&guild) {
            worn.banner = mine.nameplate_id;
        } else if own_banner_shown(app, guild) {
            worn.banner = None;
        }
    }
    worn
}

/// Whether the sheet of `guild` cannot know the community banner the user chose there (the
/// fallback): their member object shows their own banner, and their choices there have not
/// been heard (not answered yet, or failed). [`worn`] then shows no tile, which is not a
/// choice to send (review finding: "Use in all communities" would clear every fallback).
fn fallback_unknown(app: &App, guild: Snowflake) -> bool {
    app.session.personal_nameplates
        && !app.cosmetics.my_guild.contains_key(&guild)
        && own_banner_shown(app, guild)
}

/// Whether the picker of `guild` holds a personal part to send ("Wear it here" drafted, or
/// the user's own banner going along with "Use in all communities") while the connection is
/// not live: the gate would strip it and the rest would read "Saved" (review finding). Such
/// a write waits, its buttons off and its draft kept, for this connection's READY.
fn personal_waits(app: &App, personal: bool) -> bool {
    personal && !app.personal_nameplates_live()
}

/// Whether the user's member object in `guild` shows their own banner.
fn own_banner_shown(app: &App, guild: Snowflake) -> bool {
    app.session.user().is_some_and(|me| {
        app.guilds
            .by_id
            .get(&guild)
            .and_then(|record| record.members.get(&me.id))
            .and_then(|member| member.cosmetics.as_ref())
            .and_then(|cosmetics| cosmetics.nameplate.as_ref())
            .is_some_and(|plate| plate.personal)
    })
}

/// What "Wear it here" sends for the sheet of `guild`: `Patch::Keep` untouched, the user's
/// banner when on, `Patch::Clear` when off.
fn personal_patch(state: &State, app: &App, guild: Option<Snowflake>) -> Patch<Snowflake> {
    let Some(on) = state.personal else {
        return Patch::Keep;
    };
    let banner = personal_card(app, guild).and_then(|card| card.banner);
    match (on, banner) {
        (true, Some(banner)) => Patch::Set(banner.id),
        (true, None) => Patch::Keep,
        (false, _) => Patch::Clear,
    }
}

/// Whether the user wears their own banner in `guild` as the sheet shows it (the draft,
/// else what they chose there).
fn wears_personal(state: &State, app: &App, guild: Option<Snowflake>) -> Option<Snowflake> {
    let card = personal_card(app, guild)?;
    let banner = card.banner?;
    let on = match card.wear {
        WearToggle::Here { on } => state.personal.unwrap_or(on),
        WearToggle::Everywhere => false,
    };
    (on && !card.limit_zero_with_banner).then_some(banner.id)
}

/// The flag the user wears in `guild` (flag banners, #1528), as the store knows it: their own
/// choice there when the store has heard it (`GET …/members/@me/cosmetics`, which also knows
/// a flag the community hides), else what their member object shows. `None` without the
/// capability, on the Profile card, or when none.
#[must_use]
pub fn worn_flag(app: &App, guild: Option<Snowflake>) -> Option<FlagCode> {
    let guild = guild?;
    if !app.flag_banners_shown() {
        return None;
    }
    if let Some(mine) = app.cosmetics.my_guild.get(&guild)
        && mine.flag_displayed.is_some()
    {
        return mine.flag;
    }
    let me = app.session.user()?.id;
    app.guilds
        .by_id
        .get(&guild)?
        .members
        .get(&me)?
        .cosmetics
        .as_ref()?
        .flag
}

/// The flag the picker shows as chosen: the draft, else what is worn in `guild`. `None`
/// without the capability.
#[must_use]
pub fn shown_flag(app: &App, state: &State, guild: Option<Snowflake>) -> Option<FlagCode> {
    if !app.flag_banners_shown() {
        return None;
    }
    state.flag.unwrap_or_else(|| worn_flag(app, guild))
}

/// Whether `guild` does not show flag banners: bit 2 of its `nameplate_flags`, or the
/// store's answer for the user's own choices there (`flag_displayed: false`).
#[must_use]
pub fn flags_hidden(app: &App, guild: Snowflake) -> bool {
    app.guilds
        .by_id
        .get(&guild)
        .is_some_and(|record| record.guild.nameplate_flags.hide_flags())
        || app
            .cosmetics
            .my_guild
            .get(&guild)
            .is_some_and(|mine| mine.flag_displayed == Some(false))
}

/// The flag the sample rows draw: the one shown as chosen, except in a community that hides
/// flags, whose members see the banner (the samples preview what the community displays).
#[must_use]
pub fn preview_flag(app: &App, state: &State, guild: Option<Snowflake>) -> Option<FlagCode> {
    if guild.is_some_and(|guild| flags_hidden(app, guild)) {
        return None;
    }
    shown_flag(app, state, guild)
}

/// What the flag draft sends: kept untouched, else set or cleared.
fn flag_patch(state: &State, app: &App) -> Patch<FlagCode> {
    match state.flag {
        Some(flag) if app.flag_banners_shown() => flag.map_or(Patch::Clear, Patch::Set),
        _ => Patch::Keep,
    }
}

/// Whether a write carrying a flag part would leave on a connection that is not live: the
/// gate would strip it and the rest would read "Saved". It waits, as the personal part does.
fn flag_waits(app: &App, flag: bool) -> bool {
    flag && !app.flag_banners_live()
}

/// Whether "Remove" in the sheet of `guild` clears the user's own banner there: it is worn
/// there as stored (a "Wear it here" turned off and not saved leaves it worn), or the draft
/// turns it on. Never without the card (no capability: the field stays out).
fn removes_personal(state: &State, app: &App, guild: Snowflake) -> bool {
    personal_card(app, Some(guild)).is_some_and(|card| {
        card.banner.is_some()
            && match card.wear {
                WearToggle::Here { on } => on || state.personal == Some(true),
                WearToggle::Everywhere => false,
            }
    })
}

/// The banner and font the picker shows as chosen: the draft, else what is worn in `guild`.
#[must_use]
pub fn shown(state: &State, app: &App, guild: Option<Snowflake>) -> Worn {
    let worn = worn(app, guild);
    Worn {
        banner: state.banner.unwrap_or(worn.banner),
        font: state.font.unwrap_or(worn.font),
    }
}

fn patch(id: Option<Snowflake>) -> Patch<Snowflake> {
    id.map_or(Patch::Clear, Patch::Set)
}

/// The draft as a write: what was not touched is kept.
#[must_use]
pub fn draft_choice(state: &State) -> SetCosmetics {
    SetCosmetics {
        nameplate_id: state.banner.map_or(Patch::Keep, patch),
        name_font_id: state.font.map_or(Patch::Keep, patch),
        personal_nameplate_id: Patch::Keep,
        flag: state
            .flag
            .map_or(Patch::Keep, |flag| flag.map_or(Patch::Clear, Patch::Set)),
    }
}

/// Applies `message` to the picker of `guild` (`None`: the Profile card, which has only
/// "Use in all my communities") and says what the store has to be told.
pub fn update(
    state: &mut State,
    message: Message,
    app: &App,
    guild: Option<Snowflake>,
) -> Vec<UserAction> {
    match message {
        // A new pick is not saved: the last result goes (UI review finding 10).
        // Choosing a banner tile (or "None") is choosing what to wear now, so a flag worn or
        // drafted comes off with it: the flag would otherwise keep covering the banner just
        // picked, and there would be no way back from a flag short of "Remove flag" (Charles,
        // 2026-11-30). A flag picked AFTERWARDS keeps this banner as its fallback.
        Message::Banner(id) => {
            state.banner = Some(id);
            if shown_flag(app, state, guild).is_some() {
                state.flag = Some(None);
                state.flag_before_wear = None;
            }
            state.sent = None;
            Vec::new()
        }
        Message::Font(id) => {
            state.font = Some(id);
            state.sent = None;
            Vec::new()
        }
        Message::TileShown(id) => {
            state.in_view.insert(id);
            Vec::new()
        }
        Message::TileHidden(id) => {
            state.in_view.remove(&id);
            Vec::new()
        }
        Message::FontShown(id) => {
            state.fonts_in_view.insert(id);
            Vec::new()
        }
        Message::FontHidden(id) => {
            state.fonts_in_view.remove(&id);
            Vec::new()
        }
        Message::FlagOpen => {
            state.flag_list = Some(super::flag_picker::ListState::default());
            Vec::new()
        }
        Message::FlagClose => {
            state.flag_list = None;
            Vec::new()
        }
        Message::FlagQuery(query) => {
            if let Some(list) = &mut state.flag_list {
                list.query = query;
                list.offset = 0;
                list.generation = list.generation.wrapping_add(1);
            }
            Vec::new()
        }
        Message::FlagScrolled(offset) => {
            if let Some(list) = &mut state.flag_list {
                // Whole pixels, clamped to what a list can scroll.
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let pixels = if offset.is_finite() {
                    offset.clamp(0.0, 1e6) as u32
                } else {
                    0
                };
                list.offset = pixels;
            }
            Vec::new()
        }
        // One of a flag, the user's own banner, or neither: a flag turns "Wear it here" off.
        Message::FlagPick(code) => {
            if app.flag_banners_shown() {
                state.flag = Some(Some(code));
                state.flag_before_wear = None;
                if wears_personal(state, app, guild).is_some() {
                    state.personal = Some(false);
                }
                state.sent = None;
            }
            Vec::new()
        }
        Message::FlagClear => {
            if app.flag_banners_shown() {
                state.flag = Some(None);
                state.flag_before_wear = None;
                state.sent = None;
            }
            Vec::new()
        }
        Message::Save => {
            let Some(guild) = guild else {
                return Vec::new();
            };
            if !can_save(state, app, Some(guild)) {
                return Vec::new();
            }
            let mut choice = draft_choice(state);
            choice.personal_nameplate_id = personal_patch(state, app, Some(guild));
            choice.flag = flag_patch(state, app);
            if keeps(&choice) {
                return Vec::new();
            }
            state.sent = Some(Sent::Save);
            vec![UserAction::SaveCosmetics { guild, choice }]
        }
        Message::Remove => {
            let Some(guild) = guild else {
                return Vec::new();
            };
            // The flag goes too (flag banners) when one is worn or chosen here, shown or
            // hidden: a stored flag the community hides is known from the user's own choices.
            let stored_flag = shown_flag(app, state, Some(guild)).is_some()
                || (app.flag_banners_shown()
                    && app
                        .cosmetics
                        .my_guild
                        .get(&guild)
                        .is_some_and(|mine| mine.flag.is_some()));
            // Checked before anything changes: a write that would wait changes no draft.
            if flag_waits(app, stored_flag) {
                return Vec::new();
            }
            // The user's own banner comes off too when it is worn here: "Remove" takes off
            // what the community shows (personal name banners, Task 8).
            let personal = if removes_personal(state, app, guild) {
                state.personal = Some(false);
                Patch::Clear
            } else {
                Patch::Keep
            };
            let flag = if stored_flag {
                state.flag = Some(None);
                Patch::Clear
            } else {
                Patch::Keep
            };
            state.banner = Some(None);
            state.font = Some(None);
            state.sent = Some(Sent::Save);
            vec![UserAction::SaveCosmetics {
                guild,
                choice: SetCosmetics {
                    nameplate_id: Patch::Clear,
                    name_font_id: Patch::Clear,
                    personal_nameplate_id: personal,
                    flag,
                },
            }]
        }
        Message::SaveWithoutFlag => {
            state.flag = None;
            match (guild, state.sent) {
                (Some(_), Some(Sent::Save)) => update(state, Message::Save, app, guild),
                _ => update(state, Message::Everywhere, app, guild),
            }
        }
        Message::Everywhere => {
            if !can_use_everywhere(state, app, guild) {
                return Vec::new();
            }
            let choice = everywhere_choice(state, app, guild);
            if keeps(&choice) {
                return Vec::new();
            }
            state.sent = Some(Sent::Everywhere);
            state.everywhere_hidden = hidden_kind(app, &choice);
            vec![UserAction::CosmeticsEverywhere(choice)]
        }
    }
}

/// What the last save sent from this picker came to: `None` before one, and while it is on
/// its way.
#[must_use]
pub fn status(app: &App, state: &State) -> Option<String> {
    let sent = state.sent?;
    if app.cosmetics.picker_saving() {
        return None;
    }
    let outcome = &app.cosmetics.picker;
    if let Some(error) = &outcome.error {
        return Some(match error {
            CosmeticsError::Blocked => BLOCKED_SAVE.to_owned(),
            CosmeticsError::Unknown => UNKNOWN_SAVE.to_owned(),
            CosmeticsError::RateLimited { .. } => {
                rate_limited_text(error.retry_in(app.notif_settings.now()))
            }
            CosmeticsError::Other(message) if !message.trim().is_empty() => message.clone(),
            CosmeticsError::Other(_) => flaxative_core::channel_create::UNEXPECTED_ERROR.to_owned(),
            // Only the personal banner requests answer these (personal name banners).
            CosmeticsError::MaxPersonal => {
                flaxative_core::cosmetics::personal::PERSONAL_MAX.to_owned()
            }
            CosmeticsError::Busy { .. } => {
                flaxative_core::cosmetics::personal::PERSONAL_BUSY.to_owned()
            }
        });
    }
    if !outcome.saved {
        return None;
    }
    match (sent, app.cosmetics.everywhere) {
        (Sent::EverywherePersonal, Some(result)) => Some(everywhere_text_with_hidden(
            result.applied,
            result.skipped,
            result.hidden,
        )),
        (Sent::Everywhere, Some(result)) => Some(everywhere_text_hidden_by(
            result.applied,
            result.skipped,
            result.hidden,
            state.everywhere_hidden,
        )),
        _ => Some(SAVED.to_owned()),
    }
}

/// A refused write's 429 as every cosmetics surface says it (the picker, the Banners tab, the
/// moderation section and toasts), from the wait left now ([`CosmeticsError::retry_in`],
/// counted from the refusal and read again each time the text is built, so a message drawn
/// later says what is left): "You're doing that too often. Try again in 40 seconds.";
/// [`RATE_LIMIT_OVER`] once the wait is over; [`RATE_LIMITED_SAVE`] when the server named
/// none.
#[must_use]
pub fn rate_limited_text(left: Option<Duration>) -> String {
    match left {
        None => RATE_LIMITED_SAVE.to_owned(),
        Some(left) if left.is_zero() => RATE_LIMIT_OVER.to_owned(),
        Some(left) => flaxative_core::time::too_often_text(left),
    }
}

/// "in 40 seconds" (`flaxative_core::time::try_again_in`, shared with the store's refusal
/// texts).
pub use flaxative_core::time::try_again_in;

/// "Applied in 3 communities." with, when some block the banner, how many were skipped.
#[must_use]
pub fn everywhere_text(applied: u32, skipped: u32) -> String {
    let communities = |n: u32| {
        if n == 1 {
            "1 community".to_owned()
        } else {
            format!("{n} communities")
        }
    };
    // Nobody is told "Applied in 0 communities." (UI review finding 17).
    if applied == 0 {
        return match skipped {
            0 => NO_COMMUNITIES.to_owned(),
            1 => "Not applied: 1 community blocks this banner.".to_owned(),
            n => format!("Not applied: {n} communities block this banner."),
        };
    }
    let mut line = format!("Applied in {}.", communities(applied));
    match skipped {
        0 => {}
        1 => line.push_str(" 1 community blocks this banner and was skipped."),
        n => line.push_str(&format!(
            " {n} communities block this banner and were skipped."
        )),
    }
    line
}

/// [`everywhere_text`] with, when some of the communities written do not show members' own
/// banners, how many (spec §8.1): "Applied in 12 communities. 2 don't show members' own
/// banners; your banner below shows there." `hidden` is 0 without personal name banners.
#[must_use]
pub fn everywhere_text_with_hidden(applied: u32, skipped: u32, hidden: u32) -> String {
    let mut line = everywhere_text(applied, skipped);
    if applied > 0 && hidden > 0 {
        let verb = if hidden == 1 { "doesn't" } else { "don't" };
        line.push_str(&format!(
            " {hidden} {verb} show members' own banners; your banner below shows there."
        ));
    }
    line
}

/// [`everywhere_text`] with how many of the communities written do not show what was worn,
/// said for what `hidden` counts ([`HiddenKind`]): "Applied in 12 communities. 2 don't show
/// members' own banners; your banner below shows there." or "Applied in 5 communities. 1
/// doesn't show banners from other communities."
#[must_use]
pub fn everywhere_text_hidden_by(
    applied: u32,
    skipped: u32,
    hidden: u32,
    kind: HiddenKind,
) -> String {
    match kind {
        HiddenKind::Personal => everywhere_text_with_hidden(applied, skipped, hidden),
        HiddenKind::OtherCommunity => {
            let mut line = everywhere_text(applied, skipped);
            if applied > 0 && hidden > 0 {
                let verb = if hidden == 1 { "doesn't" } else { "don't" };
                line.push_str(&format!(
                    " {hidden} {verb} show banners from other communities."
                ));
            }
            line
        }
    }
}

/// What the answer to `choice` counts as hidden: members' own banners when it wears one, else a
/// community banner when it wears one (an id not in the instance catalogue).
fn hidden_kind(app: &App, choice: &SetCosmetics) -> HiddenKind {
    if !choice.personal_nameplate_id.is_keep() {
        return HiddenKind::Personal;
    }
    let Patch::Set(id) = choice.nameplate_id else {
        return HiddenKind::Personal;
    };
    let instance = app
        .cosmetics
        .catalogue
        .loaded()
        .is_some_and(|catalogue| catalogue.nameplates.iter().any(|plate| plate.id == id));
    if instance {
        HiddenKind::Personal
    } else {
        HiddenKind::OtherCommunity
    }
}

/// The banner sections of the picker of `guild` (the Profile card's: of none).
#[must_use]
pub fn sections(
    app: &App,
    guild: Option<Snowflake>,
) -> Vec<flaxative_core::selectors::cosmetics::PickerSection> {
    // Without a community nothing is worn: the store's `selected` is not read.
    picker_banners(app, guild.unwrap_or(Snowflake(0)))
}

/// The banner shown on the sample rows: the chosen one's pictures.
#[must_use]
pub fn preview_banner(app: &App, state: &State, guild: Option<Snowflake>) -> Option<RowBanner> {
    // With the "Your banner" card in a community, what the community will display, by the
    // server's rule (spec §5.3): the user's own banner where it would show, else the tile.
    if let Some(guild) = guild
        && personal_card(app, Some(guild)).is_some()
    {
        let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
            return None;
        };
        return personal_preview(app, guild, &state.draft())
            .and_then(|plate| row_banner(endpoints, &plate));
    }
    let id = shown(state, app, guild).banner?;
    sections(app, guild)
        .into_iter()
        .flat_map(|section| section.items)
        .find(|item| item.id == Some(id))
        .and_then(|item| item.banner)
}

/// The font shown on the sample rows: the chosen one's file.
#[must_use]
pub fn preview_font(app: &App, state: &State, guild: Option<Snowflake>) -> Option<RowFont> {
    let id = shown(state, app, guild).font?;
    picker_fonts(app)
        .into_iter()
        .find(|option| option.id == Some(id))
        .and_then(|option| option.font)
}

/// Whether a font the picker lists is unavailable: the client refused it (the font rules,
/// or the registry's own), or it could not be fetched.
#[must_use]
pub fn font_unavailable(font: &RowFont, fonts: &LoadedFonts, images: &Images) -> bool {
    fonts.refusal(font).is_some()
        || matches!(
            images.state(&font.url),
            ImageState::Failed { .. } | ImageState::TooLarge
        )
}

/// The still banners the picker of `guild` draws, at `scale`, at most `limit` of them: the
/// banner the sample rows show first (so a pick previews at once wherever its tile is), the
/// "Your banner" card's still, then the tiles in or near the scroll area ([`State::in_view`]) in order; before any tile has
/// said it is in view, the first tiles. A tile further away is asked for once it scrolls
/// near (review of PR #1490: the first `limit` tiles alone left the others blank).
#[must_use]
pub fn wanted_banners(
    app: &App,
    state: &State,
    guild: Option<Snowflake>,
    scale: f32,
    limit: usize,
) -> Vec<Url> {
    let mut urls: Vec<Url> = Vec::new();
    let mut push = |url: &Url| {
        if urls.len() < limit && !urls.contains(url) {
            urls.push(url.clone());
        }
    };
    if let Some(banner) = preview_banner(app, state, guild) {
        push(banner.still_at(scale));
    }
    // The "Your banner" card's still (personal name banners, Task 8).
    if let Some(pictures) = personal_card(app, guild).and_then(|card| card.pictures) {
        push(pictures.still_at(scale));
    }
    let first_frame = state.in_view.is_empty();
    for item in sections(app, guild)
        .iter()
        .flat_map(|section| &section.items)
    {
        let in_view = first_frame || item.id.is_some_and(|id| state.in_view.contains(&id));
        if let (true, Some(banner)) = (in_view, &item.banner) {
            push(banner.still_at(scale));
        }
    }
    urls
}

/// The fonts the picker of `guild` lists that the registry wants fetched, every one of them
/// (no cap: Charles, 2026-11-27), in two parts: first the font the sample rows show and those
/// of the rows in or near the scroll area ([`State::fonts_in_view`]), in list order; then
/// every other one, in list order, to load in the background. The shell asks for a few at a
/// time (`media::fonts_to_request`), so the rows in view are in their fonts first, and the
/// others are by the time they scroll into view (or soon after).
#[must_use]
pub fn wanted_fonts(
    app: &App,
    state: &State,
    guild: Option<Snowflake>,
    fonts: &LoadedFonts,
) -> (Vec<RowFont>, Vec<RowFont>) {
    let mut shown: Vec<RowFont> = Vec::new();
    let mut rest: Vec<RowFont> = Vec::new();
    let push = |list: &mut Vec<RowFont>, others: &[RowFont], font: RowFont| {
        let same = |f: &RowFont| f.url == font.url;
        if fonts.want(&font) && !list.iter().any(same) && !others.iter().any(same) {
            list.push(font);
        }
    };
    if let Some(font) = preview_font(app, state, guild) {
        push(&mut shown, &[], font);
    }
    let options = picker_fonts(app);
    for option in &options {
        if let (Some(id), Some(font)) = (option.id, &option.font)
            && state.fonts_in_view.contains(&id)
        {
            push(&mut shown, &[], font.clone());
        }
    }
    for font in options.into_iter().filter_map(|option| option.font) {
        push(&mut rest, &shown, font);
    }
    (shown, rest)
}

/// The user's own name with each font the picker lists that is registered, to be checked
/// in it (`LoadedFonts::wants_name`): the samples and the font rows draw that name.
#[must_use]
pub fn wanted_names(
    app: &App,
    guild: Option<Snowflake>,
    fonts: &LoadedFonts,
) -> Vec<(RowFont, String)> {
    let Some((_, name)) = me(app, guild) else {
        return Vec::new();
    };
    let mut wanted: Vec<(RowFont, String)> = Vec::new();
    for font in picker_fonts(app)
        .into_iter()
        .filter_map(|option| option.font)
    {
        if fonts.wants_name(&font, &name) && !wanted.iter().any(|(f, _)| f.url == font.url) {
            wanted.push((font, name.clone()));
        }
    }
    wanted
}

/// The user's name and avatar in `guild` (their own without one).
fn me(app: &App, guild: Option<Snowflake>) -> Option<(Snowflake, String)> {
    let me = app.session.user()?.id;
    Some((
        me,
        flaxative_core::selectors::members::display_name(app, me, guild),
    ))
}

/// The still URL of the user's avatar the sample rows draw, when it is a picture.
#[must_use]
pub fn sample_avatar(app: &App, guild: Option<Snowflake>) -> Option<Url> {
    let (me, _) = me(app, guild)?;
    match media::user_avatar(app, me, guild) {
        flaxative_core::Avatar::Remote(image) => Some(image.still),
        flaxative_core::Avatar::Default(_) => None,
    }
}

/// What the picker draws with.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub app: &'a App,
    /// The community it is for; `None` on the Profile card.
    pub guild: Option<Snowflake>,
    pub state: &'a State,
    pub media: &'a media::State,
    /// The name fonts loaded this run, when the view has them.
    pub fonts: Option<&'a LoadedFonts>,
}

impl Context<'_> {
    /// The choice to border: the draft, else, in a community, what is worn there. On the
    /// Profile card nothing is worn, so only a pick is bordered.
    fn highlighted(
        &self,
        draft: Option<Option<Snowflake>>,
        part: fn(Worn) -> Option<Snowflake>,
    ) -> Option<Option<Snowflake>> {
        draft.or_else(|| self.guild.map(|_| part(worn(self.app, self.guild))))
    }

    /// The font the user's own name `name` is drawn in, wearing `font`: it once the name
    /// passed its check in it (`LoadedFonts::font_for_name`), else the default.
    fn font_of(&self, font: Option<&RowFont>, name: &str) -> Font {
        font.and_then(|font| self.fonts?.font_for_name(font, name))
            .unwrap_or(FONT_SANS_MEDIUM)
    }

    fn unavailable(&self, font: &RowFont) -> bool {
        self.fonts
            .is_some_and(|fonts| font_unavailable(font, fonts, &self.media.images))
    }
}

/// The themes of the two sample rows: the window's, then the other one (Light after any dark
/// theme, Dark after Light).
#[must_use]
pub fn sample_themes(current: Theme) -> [Theme; 2] {
    [current, palette::opposite(&current)]
}

/// Whether a write keeps everything as it is (nothing to send).
fn keeps(choice: &SetCosmetics) -> bool {
    choice.changes_nothing()
}

/// What "Use in all communities" sends from the picker of `guild`: in a community, what it
/// shows (picked or worn there); on the Profile card, only what was picked.
fn everywhere_choice(state: &State, app: &App, guild: Option<Snowflake>) -> SetCosmetics {
    match guild {
        Some(id) => {
            let shown = shown(state, app, guild);
            // An unknown fallback with no tile picked is kept as each community has it.
            let nameplate_id = if state.banner.is_none() && fallback_unknown(app, id) {
                Patch::Keep
            } else {
                patch(shown.banner)
            };
            SetCosmetics {
                nameplate_id,
                name_font_id: patch(shown.font),
                // The user's own banner goes along when the sheet wears it.
                personal_nameplate_id: wears_personal(state, app, guild)
                    .map_or(Patch::Keep, Patch::Set),
                // The flag shown here goes along, or its removal (flag banners).
                // A stored flag goes along only while it is displayed: one the user may not
                // wear (the feature off for them) would make the server refuse the whole
                // write, so an untouched hidden flag is kept as each community has it.
                flag: match state.flag {
                    Some(_) => flag_patch(state, app),
                    None => worn_flag(app, guild)
                        .filter(|_| {
                            app.cosmetics
                                .my_guild
                                .get(&id)
                                .is_none_or(|mine| mine.flag_displayed != Some(false))
                        })
                        .map_or(Patch::Keep, Patch::Set),
                },
            }
        }
        None => SetCosmetics {
            flag: flag_patch(state, app),
            ..draft_choice(state)
        },
    }
}

/// Whether "Save" has something to send: a banner or a font was picked (UI review finding
/// 17; disabled otherwise). A "Wear it here" draft waits, with "Save" off, while the
/// connection is not live ([`personal_waits`]); `guild` is the sheet's.
#[must_use]
pub fn can_save(state: &State, app: &App, guild: Option<Snowflake>) -> bool {
    let flag = !flag_patch(state, app).is_keep();
    guild.is_some()
        && (!keeps(&SetCosmetics {
            flag: flag_patch(state, app),
            ..draft_choice(state)
        }) || state.personal.is_some())
        && !personal_waits(app, state.personal.is_some())
        && !flag_waits(app, flag)
}

/// Whether "Remove" can be sent now: not while it would take off a flag on a connection that
/// is not live (it waits, as a flag save does).
#[must_use]
pub fn can_remove(state: &State, app: &App, guild: Snowflake) -> bool {
    let stored = shown_flag(app, state, Some(guild)).is_some()
        || (app.flag_banners_shown()
            && app
                .cosmetics
                .my_guild
                .get(&guild)
                .is_some_and(|mine| mine.flag.is_some()));
    !flag_waits(app, stored)
}

/// The user's own choices in `guild` the "Flag" needs, once per opening of the sheet: on a
/// server with flag banners (the "Your banner" card asks for them on one with personal
/// banners; the store asks once either way).
pub fn sync_flag(state: &mut State, app: &App, guild: Snowflake) -> Vec<UserAction> {
    if !app.flag_banners_shown() || state.flag_asked == Some(guild) {
        return Vec::new();
    }
    state.flag_asked = Some(guild);
    vec![UserAction::LoadMyGuildCosmetics { guild }]
}

/// Whether "Use in all communities" ("Use in all my communities") has something to send,
/// now: not while the user's own banner would go along on a connection that is not live.
#[must_use]
pub fn can_use_everywhere(state: &State, app: &App, guild: Option<Snowflake>) -> bool {
    let choice = everywhere_choice(state, app, guild);
    !keeps(&choice)
        && !personal_waits(app, !choice.personal_nameplate_id.is_keep())
        && !flag_waits(app, !choice.flag.is_keep())
}

/// The picture the sample rows draw: the chosen banner's animation, looping, from its first
/// frame since the picker began to show it (or since it arrived, when later), while it plays
/// (`media::State::follow_preview` of [`sample_animation_wanted`]); else its still.
#[must_use]
pub fn sample_picture(cx: Context<'_>) -> Option<iced::widget::image::Handle> {
    let banner = preview_banner(cx.app, cx.state, cx.guild)?;
    let scale = media::banner_scale(cx.app, cx.media);
    let animated = banner
        .animated_at(scale)
        .filter(|_| crate::screens::entity_settings::guild::banners::animation_allowed(cx.app));
    cx.media.preview_banner(banner.still_at(scale), animated)
}

/// The flag the sample rows draw (flag banners): its raster once made, waving while banners
/// may animate (the picker's preview plays with no hover, as a banner's does), else still.
/// `None` while it has no raster: the samples then draw the banner.
#[must_use]
pub fn sample_flag(
    cx: Context<'_>,
    light: bool,
) -> Option<(
    crate::widgets::flag_banner::Banner,
    crate::widgets::flag_banner::Motion,
)> {
    use crate::widgets::flag_banner::{Lookup, Motion, texture_for_row};
    let code = preview_flag(cx.app, cx.state, cx.guild)?;
    let size = texture_for_row(iced::Size::new(
        super::member_list::ROW_WIDTH,
        super::member_list::PLAIN_ROW_HEIGHT,
    ));
    let Lookup::Ready(handle) = cx.media.flags.lookup(&code, size, light) else {
        return None;
    };
    let motion = match cx.media.preview_flag_wave() {
        Some(since)
            if crate::screens::entity_settings::guild::banners::animation_allowed(cx.app) =>
        {
            Motion::Waving { since }
        }
        _ => Motion::Still,
    };
    Some((handle, motion))
}

/// The animation the open picker's sample rows play ([`sample_picture`]), for the shell to
/// ask for: the chosen banner's, with no hover, while banners may animate (not under reduced
/// motion, the window focused or "Stay fully interactive when unfocused" on; "Show member
/// name styles" has no say here); `None` for a still banner, "None", or when nothing may
/// animate.
#[must_use]
pub fn sample_animation_wanted(cx: Context<'_>) -> Option<Url> {
    let banner = preview_banner(cx.app, cx.state, cx.guild)?;
    crate::screens::entity_settings::guild::banners::animation_allowed(cx.app)
        .then(|| {
            banner
                .animated_at(media::banner_scale(cx.app, cx.media))
                .cloned()
        })
        .flatten()
}

/// `name` cut to fit `width` at `size` in `font`, an ellipsis at its end when it had to be
/// cut (UI review finding 11).
#[must_use]
pub fn fitted(name: &str, font: Font, size: f32, width: f32) -> String {
    use crate::widgets::inline_flow::measure_text;
    if measure_text(name, font, size) <= width {
        return name.to_owned();
    }
    let chars: Vec<char> = name.chars().collect();
    let mut keep = chars.len();
    while keep > 0 {
        keep -= 1;
        let cut: String = chars[..keep]
            .iter()
            .collect::<String>()
            .trim_end()
            .to_owned()
            + "…";
        if measure_text(&cut, font, size) <= width {
            return cut;
        }
    }
    "…".to_owned()
}

/// The two live sample rows: the user's avatar and name at the member list's size, with
/// what is chosen, in the window's theme and in the other one (Light with a dark theme, Dark
/// with Light).
pub fn samples<'a>(cx: Context<'_>) -> Element<'a, Message> {
    let Some((me, name)) = me(cx.app, cx.guild) else {
        return Column::new().into();
    };
    let picture = sample_picture(cx);
    let font = preview_font(cx.app, cx.state, cx.guild);
    let font = cx.font_of(font.as_ref(), &name);
    let avatar = media::user_avatar(cx.app, me, cx.guild);
    let [current, other] = sample_themes(palette::view_theme());
    let around = sample_backdrop(cx.guild, &current);
    let sample = |theme: Theme| {
        // The banner of the theme the sample row is drawn in.
        let flag = sample_flag(cx, palette::is_light(&theme));
        super::member_list::sample_row(
            cx.media.avatar(&avatar, media::Animate::No),
            &name,
            font,
            picture.as_ref(),
            flag.as_ref(),
            theme,
            around,
        )
    };
    row![sample(current), sample(other)]
        .spacing(SAMPLE_GAP)
        .into()
}

/// The colour the samples lie on in the window's `theme`: the community sheet's card
/// (`modal::card_style`, `--background-secondary`) in a community, else the settings page
/// (the Profile card has no background of its own). The samples' rounded corners are cut in
/// it (Charles, 2026-11-27).
fn sample_backdrop(guild: Option<Snowflake>, theme: &Theme) -> iced::Color {
    if guild.is_some() {
        theme.colors().background_secondary
    } else {
        palette::settings_content(theme)
    }
}

fn section_title<'a>(title: &str) -> Element<'a, Message> {
    text(title.to_owned())
        .size(SECTION_TITLE_SIZE)
        .line_height(Pixels(SECTION_TITLE_LINE))
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        })
        .into()
}

fn subtitle<'a>(title: &str) -> Element<'a, Message> {
    text(title.to_owned())
        .size(SUBTITLE_SIZE)
        .line_height(Pixels(SUBTITLE_LINE))
        .font(FONT_SANS_SEMIBOLD)
        .style(palette::text::muted)
        .wrapping(Wrapping::None)
        .into()
}

/// The style of a pickable box, its border the brand's when `selected`.
fn choice_style(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme: &Theme, status: button::Status| {
        let colors = theme.colors();
        let background = match status {
            button::Status::Hovered | button::Status::Pressed => colors.background_modifier_hover,
            _ => colors.background_tertiary,
        };
        button::Style {
            background: Some(background.into()),
            text_color: colors.text_primary,
            border: border::rounded(TILE_RADIUS + TILE_PADDING)
                .width(SELECTED_BORDER)
                .color(if selected {
                    colors.brand_primary
                } else {
                    iced::Color::TRANSPARENT
                }),
            ..button::Style::default()
        }
    }
}

fn tile<'a>(cx: Context<'_>, item: &PickerItem, selected: bool) -> Element<'a, Message> {
    let picture: Element<'a, Message> = match item.banner.as_ref().and_then(|banner| {
        cx.media
            .images
            .get(banner.still_at(media::banner_scale(cx.app, cx.media)))
    }) {
        Some(handle) => image(handle.clone())
            .width(TILE_WIDTH)
            .height(TILE_HEIGHT)
            .content_fit(iced::ContentFit::Cover)
            .border_radius(crate::theme::view_corner(TILE_RADIUS))
            .into(),
        // "None", and a banner whose picture has not loaded: the empty tile.
        None => container(text(String::new()))
            .width(TILE_WIDTH)
            .height(TILE_HEIGHT)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_secondary.into()),
                border: border::rounded(TILE_RADIUS),
                ..container::Style::default()
            })
            .into(),
    };
    let name = container(
        text(fitted(
            &item.name,
            FONT_SANS_MEDIUM,
            TILE_NAME_SIZE,
            TILE_WIDTH,
        ))
        .size(TILE_NAME_SIZE)
        .line_height(Pixels(TILE_NAME_LINE))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None),
    )
    .width(TILE_WIDTH)
    .clip(true);
    let tile = button(column![picture, name].spacing(TILE_PADDING))
        .padding(TILE_PADDING)
        .style(choice_style(selected))
        .on_press(Message::Banner(item.id));
    // A banner's tile says when it comes near the scroll area and leaves it, so that only
    // the pictures near it are asked for ([`wanted_banners`]).
    match (item.id, &item.banner) {
        (Some(id), Some(_)) => sensor(tile)
            .key(id.0)
            .anticipate(TILE_ANTICIPATE)
            .on_show(move |_| Message::TileShown(id))
            .on_hide(Message::TileHidden(id))
            .into(),
        _ => tile.into(),
    }
}

/// "Name banner": "None", "Instance", then one section per community with banners, each a
/// wrap of tiles; the chosen one bordered.
pub fn banners<'a>(cx: Context<'_>) -> Element<'a, Message> {
    let chosen = cx.highlighted(cx.state.banner, |worn| worn.banner);
    // While the user wears their own banner here, the tiles choose the fallback.
    let title = match cx.guild {
        Some(guild) if tiles_are_fallback(cx.app, guild, &cx.state.draft()) => NAME_BANNER_FALLBACK,
        _ => NAME_BANNER,
    };
    let mut column = Column::new().spacing(ITEMS_GAP).push(section_title(title));
    for section in sections(cx.app, cx.guild) {
        match &section.title {
            // The "None" tile names itself.
            PickerTitle::None => {}
            PickerTitle::Instance => column = column.push(subtitle(INSTANCE)),
            PickerTitle::Community { name, .. } => column = column.push(subtitle(name)),
        }
        let tiles: Vec<Element<'a, Message>> = section
            .items
            .iter()
            .map(|item| tile(cx, item, chosen == Some(item.id)))
            .collect();
        column = column.push(
            Row::with_children(tiles)
                .spacing(TILE_GAP)
                .wrap()
                .vertical_spacing(TILE_GAP),
        );
    }
    column.into()
}

/// The font the row of `option` draws the user's name in: the option's own once it is
/// registered and the name passed its check in it, else `FONT_SANS_MEDIUM` (also for an
/// unavailable font, and for "Default").
#[must_use]
pub fn font_row_font(cx: Context<'_>, option: &FontOption) -> Font {
    let name = me(cx.app, cx.guild)
        .map(|(_, name)| name)
        .unwrap_or_default();
    row_font_for(cx, option, &name).0
}

/// The font the row of `option` draws `name` in, and whether the option is unavailable.
fn row_font_for(cx: Context<'_>, option: &FontOption, name: &str) -> (Font, bool) {
    let unavailable = option
        .font
        .as_ref()
        .is_some_and(|font| cx.unavailable(font));
    let font = if unavailable {
        FONT_SANS_MEDIUM
    } else {
        cx.font_of(option.font.as_ref(), name)
    };
    (font, unavailable)
}

fn font_row<'a>(
    cx: Context<'_>,
    option: &FontOption,
    name: &str,
    selected: bool,
) -> Element<'a, Message> {
    let (font, unavailable) = row_font_for(cx, option, name);
    let mut detail = option.display_name.clone();
    if unavailable {
        detail = format!("{detail} · {UNAVAILABLE}");
    } else if !option.licence_line.is_empty() {
        detail = format!("{detail} · {}", option.licence_line);
    }
    let content = row![
        container(
            text(name.to_owned())
                .size(FONT_NAME_SIZE)
                .line_height(Pixels(FONT_NAME_LINE))
                .font(font)
                .wrapping(Wrapping::None)
        )
        .width(Length::FillPortion(1))
        .clip(true),
        container(
            text(detail)
                .size(SUBTITLE_SIZE)
                .line_height(Pixels(SUBTITLE_LINE))
                .style(if unavailable {
                    palette::text::danger
                } else {
                    palette::text::muted
                })
                .wrapping(Wrapping::None)
        )
        .width(Length::FillPortion(2))
        .clip(true),
    ]
    .spacing(ITEMS_GAP)
    .align_y(Center);
    let mut row = button(content)
        .width(Fill)
        .padding(FONT_ROW_PADDING)
        .style(choice_style(selected));
    if !unavailable {
        row = row.on_press(Message::Font(option.id));
    }
    // A font's row says when it comes near the scroll area and leaves it, so that the fonts
    // of the rows in view are asked for first ([`wanted_fonts`]).
    match (option.id, &option.font) {
        (Some(id), Some(_)) => sensor(row)
            .key(id.0)
            .anticipate(FONT_ROW_ANTICIPATE)
            .on_show(move |_| Message::FontShown(id))
            .on_hide(Message::FontHidden(id))
            .into(),
        _ => row.into(),
    }
}

/// "Name font": "Default", then the instance's fonts, each the user's name in it with its
/// name and licence line; a font the client refused is unavailable and cannot be picked.
pub fn fonts<'a>(cx: Context<'_>) -> Element<'a, Message> {
    let name = me(cx.app, cx.guild)
        .map(|(_, name)| name)
        .unwrap_or_default();
    let chosen = cx.highlighted(cx.state.font, |worn| worn.font);
    picker_fonts(cx.app)
        .iter()
        .fold(
            Column::new()
                .spacing(ITEMS_GAP)
                .push(section_title(NAME_FONT)),
            |column, option| column.push(font_row(cx, option, &name, chosen == Some(option.id))),
        )
        .into()
}

/// The status line under the sections, when there is one: muted, an error in the danger
/// colour. The outcome of the "Your banner" card's button is the card's
/// (`personal_banner::view`), not this line's.
pub fn status_line<'a>(app: &App, state: &State) -> Option<Element<'a, Message>> {
    if state.sent == Some(Sent::EverywherePersonal) {
        return None;
    }
    let line = status(app, state)?;
    let error = app.cosmetics.picker.error.is_some();
    Some(
        text(line)
            .size(SECTION_TITLE_SIZE)
            .line_height(Pixels(SECTION_TITLE_LINE))
            .style(if error {
                palette::text::danger
            } else {
                palette::text::muted
            })
            .into(),
    )
}

/// The samples, the banners and the fonts, one under the other (the status line goes in
/// the footer, beside the buttons: [`status_line`]).
pub fn body<'a>(cx: Context<'_>) -> Element<'a, Message> {
    column![samples(cx)]
        .push(super::flag_picker::section(cx))
        .push(banners(cx))
        .push(fonts(cx))
        .spacing(SECTION_GAP)
        .width(Fill)
        .into()
}

/// [`body`] with the "Your banner" card (personal name banners, Task 8) between the sample
/// rows and the banner tiles, when there is one; without it, exactly [`body`].
pub fn body_with_card<'a, M: 'a>(
    cx: Context<'_>,
    card: Option<Element<'a, M>>,
    map: fn(Message) -> M,
) -> Element<'a, M> {
    let Some(card) = card else {
        return body(cx).map(map);
    };
    column![samples(cx).map(map), card]
        .push(super::flag_picker::section(cx).map(|section| section.map(map)))
        .push(banners(cx).map(map))
        .push(fonts(cx).map(map))
        .spacing(SECTION_GAP)
        .width(Fill)
        .into()
}

/// A button of the picker: "Save" primary, the others secondary; disabled while a save is on
/// its way, and when it has nothing to send (`enabled` false).
pub fn action<'a>(
    app: &App,
    label: &str,
    primary: bool,
    enabled: bool,
    message: Message,
) -> Element<'a, Message> {
    let button = if primary {
        buttons::primary(label)
    } else {
        buttons::secondary(label)
    };
    let button = button.width(Length::Shrink);
    if app.cosmetics.picker_saving() || !enabled {
        button.into()
    } else {
        button.on_press(message).into()
    }
}

/// Whether the account is logged in to a server with member cosmetics: the picker shows only
/// then.
#[must_use]
pub fn available(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.cosmetics_supported()
}
