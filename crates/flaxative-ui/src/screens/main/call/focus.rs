//! The focused stream: the watched stream fills a 16:9 area, the others are under it (spec
//! §10 "Focus layout"; `fork:fluxer_app/src/features/voice/components/{VoiceCallLayoutContent.tsx,VoiceCallView.module.css:471-622,735-800},StreamFocusHeaderInfo.tsx`).
//!
//! ```text
//! in the window                          fullscreen (the window's)
//! +--------------------------------+     +--------------------------------+
//! | ada's screen [720p] (o)(o)     |     |                                |
//! |   +------------------------+   |     |   +------------------------+   |
//! |   |     focused stream     |   |     |   |     focused stream     |   |
//! |   +------------------------+   |     |   +------------------------+   |
//! |              [v]               |     |          [users ^]             |
//! |   +----+ +----+ +----+         |     | [tile][tile][tile]  members row|
//! |   mini grid of the others      |     |        [control bar]   [vol][x]|
//! |        [control bar]   [vol][x]|     +--------------------------------+
//! +--------------------------------+
//! ```
//!
//! Watching a stream pins it ([`State::sync`](super::State::sync)); [`focused`] says which
//! tile that is. A left click on another watched stream, in the mini grid or the members
//! row, pins that one instead ([`stream_tile::small`], [`Message::FocusStream`]). A participant pinned by "Focus this person" / "Focus this device" (Camera
//! spec §10.3) is drawn the same way, their camera or their avatar large, without the
//! stream's header; [`target`] says which of the two is focused. [`layout`] is the geometry,
//! [`view`] draws it. The control bar and the corner controls are the call view's
//! ([`super::view`]).

use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{Column, Row, Stack, button, container, responsive, scrollable, svg, text};
use iced::{Bottom, Center, Color, Fill, Length, Padding, Size, border};

use super::grid::{self, Entry};
use super::info_pill::{self, hud_shadow};
use super::stream_tile::{self, StreamTileModel};
use super::tile::{self, TileModel};
use super::{CallModel, Message, State, VOICE_HUD_BORDER, VOICE_TEXT_STRONG};
use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::avatar;
use crate::widgets::tooltip::tooltip_for;

/// `HIDE_PARTICIPANTS_DESCRIPTOR`, `SHOW_PARTICIPANTS_DESCRIPTOR`: the toggle in the window.
pub const HIDE_PARTICIPANTS: &str = "Hide participants";
pub const SHOW_PARTICIPANTS: &str = "Show participants";
/// `HIDE_MEMBERS_DESCRIPTOR`, `SHOW_MEMBERS_DESCRIPTOR`: the toggle in fullscreen.
pub const HIDE_MEMBERS: &str = "Hide members";
pub const SHOW_MEMBERS: &str = "Show members";

/// `S_SCREEN_DESCRIPTOR`: the header over a focused stream.
#[must_use]
pub fn screen_title(name: &str) -> String {
    format!("{name}'s screen")
}

/// The participants toggle's label, in fullscreen or in the window, while they are hidden
/// or shown.
#[must_use]
pub fn participants_label(fullscreen: bool, hidden: bool) -> &'static str {
    match (fullscreen, hidden) {
        (false, false) => HIDE_PARTICIPANTS,
        (false, true) => SHOW_PARTICIPANTS,
        (true, false) => HIDE_MEMBERS,
        (true, true) => SHOW_MEMBERS,
    }
}

/// `--focus-main-aspect-ratio-value`.
const ASPECT: f32 = 16.0 / 9.0;
/// `.focusLayoutMain { max-height: min(76dvh, calc(100cqh - 3rem)) }`.
const WINDOW_SHARE: f32 = 0.76;
const AREA_MARGIN: f32 = 48.0;
/// `.focusMiniGrid`: `--focus-mini-grid-gap: 0.75rem`, `--focus-mini-tile-max-width:
/// 23.75rem`; `.focusMiniGridSection { width: min(96%, 105rem) }`.
const MINI_GAP: f32 = 12.0;
const MINI_TILE_MAX: f32 = 380.0;
/// The mini grid's tiles keep the grid's corners, `--radius-lg`.
const MINI_TILE_RADIUS: f32 = 12.0;
const MINI_SECTION_SHARE: f32 = 0.96;
const MINI_SECTION_MAX: f32 = 1680.0;
/// `.focusLayoutMembersRow`: `gap: 0.5rem`, `padding: 0.375rem …`; its tiles are
/// `(row height − 0.75rem) × 16 / 9` wide, `border-radius: 0.5rem`.
const ROW_GAP: f32 = 8.0;
const ROW_PADDING_Y: f32 = 6.0;
const ROW_TILE_RADIUS: f32 = 8.0;
/// `--voice-focus-control-clearance: 4.5rem`: the room the control bar takes at the bottom.
pub const CONTROL_CLEARANCE: f32 = 72.0;
/// `--voice-focus-members-row-height: clamp(4rem, clamp(5.375rem, 13cqh, 7rem), 40cqh)`.
const ROW_MIN: f32 = 64.0;
const ROW_PREFERRED: (f32, f32, f32) = (86.0, 0.13, 112.0);
const ROW_MAX_SHARE: f32 = 0.4;
/// The header line: `.streamFocusInfo { height: 2rem; gap: 0.5rem }`, the name 14 px/500,
/// the spectators' avatars 20 px (at most 5).
const HEADER_HEIGHT: f32 = 32.0;
const HEADER_GAP: f32 = 8.0;
const HEADER_PADDING: Padding = Padding {
    top: 4.0,
    right: 16.0,
    bottom: 4.0,
    left: 16.0,
};
const NAME_SIZE: f32 = 14.0;
const SPECTATOR_AVATAR: f32 = 20.0;
const SPECTATORS_SHOWN: usize = 5;
/// `.focusMembersToggle`: 2 rem high, `padding: 0 0.75rem`, `gap: 0.375rem`, 1 rem icons, a
/// pill; `.carouselToggle`: 2.5 rem square, `border-radius: 0.9375rem`.
const TOGGLE_HEIGHT: f32 = 32.0;
const TOGGLE_PADDING_X: f32 = 12.0;
const TOGGLE_GAP: f32 = 6.0;
const TOGGLE_ICON: f32 = 16.0;
const CAROUSEL_TOGGLE: f32 = 40.0;
const CAROUSEL_RADIUS: f32 = 15.0;
/// Around the column of the window layout: `.focusLayoutScrollBody { gap }`.
const COLUMN_GAP: f32 = 12.0;

fn sanitize(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// The largest 16:9 size within `width` × `height`.
fn fit(width: f32, height: f32) -> Size {
    let width = sanitize(width).min(sanitize(height) * ASPECT);
    Size::new(width, width / ASPECT)
}

/// The focused stream's area in the window: 16:9, as wide as `area` allows, at most
/// `min(76 % of the window's height, area height − 3 rem)` high. Square corners.
#[must_use]
pub fn main_size(area: Size, window_height: f32) -> Size {
    let max_height =
        (WINDOW_SHARE * sanitize(window_height)).min(sanitize(area.height) - AREA_MARGIN);
    fit(area.width, max_height)
}

/// `VoiceFocusLayoutMetrics.ts`, the focus layout with the participants shown
/// (`.focusExpandedScrollBody`): the stream gives up the height of the toggle
/// (`FOCUS_EXPANDED_TOGGLE_HEIGHT_PX`), the gaps (`FOCUS_EXPANDED_RESERVED_STATIC_GAP_PX`)
/// and one row of the mini grid, but stays at least `FOCUS_EXPANDED_MAIN_MIN_HEIGHT_PX`
/// high; `.focusExpandedMainGridViewport { max-width: 95rem }`.
const EXPANDED_TOGGLE_HEIGHT: f32 = 44.0;
const EXPANDED_STATIC_GAP: f32 = 40.0;
const EXPANDED_MAIN_MIN_HEIGHT: f32 = 180.0;
const EXPANDED_MAIN_MAX_WIDTH: f32 = 1520.0;

/// The focused stream's area in the window while the participants are shown under it, in
/// `area`, with mini grid rows `row_height` high: 16:9, at most `max(180 px, area height −
/// (toggle + gaps + one row))` high (`resolveFocusExpandedMainMetrics`), so that the first
/// row of tiles is on screen above the control bar (#612).
#[must_use]
pub fn expanded_main_size(area: Size, row_height: f32) -> Size {
    let reserved = EXPANDED_TOGGLE_HEIGHT + EXPANDED_STATIC_GAP + sanitize(row_height);
    let max_height = EXPANDED_MAIN_MIN_HEIGHT.max(sanitize(area.height) - reserved);
    fit(
        sanitize(area.width).min(EXPANDED_MAIN_MAX_WIDTH),
        max_height,
    )
}

/// The height of the fullscreen members row in a call area `height` high.
#[must_use]
pub fn members_row_height(height: f32) -> f32 {
    let height = sanitize(height);
    let (min, share, max) = ROW_PREFERRED;
    let preferred = (share * height).clamp(min, max);
    ROW_MIN.max(preferred.min(ROW_MAX_SHARE * height))
}

/// `.focusLayoutMembersRow { padding-inline: clamp(0.75rem, 2vw, 1.5rem) }`, around the
/// tiles while the row scrolls.
#[must_use]
pub fn members_row_padding(width: f32) -> f32 {
    (0.02 * sanitize(width)).clamp(12.0, 24.0)
}

/// The width of a members row of `count` tiles `tile_width` wide, without its padding.
#[expect(clippy::cast_precision_loss, reason = "tile counts are small")]
#[must_use]
pub fn members_row_width(count: usize, tile_width: f32) -> f32 {
    if count == 0 {
        return 0.0;
    }
    count as f32 * sanitize(tile_width) + (count - 1) as f32 * ROW_GAP
}

/// Which of `count` items `size` long, `gap` apart, the first at `start` in a scrolled
/// content, are shown in the span `offset .. offset + viewport` of it (an item touching the
/// span counts). The original subscribes a camera while its tile intersects the screen
/// (`useIntersection`, `voice_participant_tile/hooks.ts:137-160`): its `rootMargin: 120px`
/// widens the window's box only, while a scroll container on the way (the members row, the
/// window's scroll body) clips without a margin, so a tile scrolled out of it is not shown
/// (#998, spec §16 D14).
#[expect(clippy::cast_precision_loss, reason = "item counts are small")]
#[must_use]
pub fn visible_items(
    start: f32,
    size: f32,
    gap: f32,
    count: usize,
    offset: f32,
    viewport: f32,
) -> std::ops::Range<usize> {
    let (size, gap) = (sanitize(size), sanitize(gap));
    let (top, bottom) = (sanitize(offset), sanitize(offset) + sanitize(viewport));
    let shown = |index: usize| {
        let from = start + index as f32 * (size + gap);
        from + size >= top && from <= bottom
    };
    let Some(first) = (0..count).find(|&index| shown(index)) else {
        return 0..0;
    };
    let end = (first..count).find(|&index| !shown(index)).unwrap_or(count);
    first..end
}

/// An offset reported by a scrollable, kept within what content `content` long in a
/// viewport `viewport` long can scroll: an offset left from an earlier layout (the
/// scrollable reports nothing while its content fits) never hides a tile.
fn clamp_offset(offset: f32, content: f32, viewport: f32) -> f32 {
    sanitize(offset).min(sanitize(content - viewport))
}

/// The others of the members row (fullscreen) that are on screen, as indices into them:
/// all while the row fits `width` with its padding, else those in the part of the scrolled
/// row shown at `offset`.
#[must_use]
pub fn members_row_shown(
    count: usize,
    tile_width: f32,
    width: f32,
    offset: f32,
) -> std::ops::Range<usize> {
    let padding = members_row_padding(width);
    let content = members_row_width(count, tile_width) + 2.0 * padding;
    if content <= sanitize(width) {
        return 0..count;
    }
    let offset = clamp_offset(offset, content, width);
    visible_items(padding, tile_width, ROW_GAP, count, offset, width)
}

/// Where the window layout's mini grid starts in its scroll body: under the focused tile and
/// the participants toggle.
fn mini_grid_top(main_height: f32) -> f32 {
    sanitize(main_height) + COLUMN_GAP + CAROUSEL_TOGGLE + COLUMN_GAP
}

/// The others of the mini grid (in the window) that are on screen, as indices into them:
/// those of the rows in the part of the scroll body `viewport` high shown at `offset`,
/// under a focused tile `main_height` high.
#[must_use]
pub fn mini_grid_shown(
    count: usize,
    columns: usize,
    tile_height: f32,
    main_height: f32,
    viewport: f32,
    offset: f32,
) -> std::ops::Range<usize> {
    let columns = columns.max(1);
    let rows = count.div_ceil(columns);
    let top = mini_grid_top(main_height);
    let content =
        top + if rows == 0 {
            0.0
        } else {
            members_column_height(rows, tile_height)
        } + COLUMN_GAP;
    let offset = clamp_offset(offset, content, viewport);
    let shown = visible_items(top, tile_height, MINI_GAP, rows, offset, viewport);
    (shown.start * columns).min(count)..(shown.end * columns).min(count)
}

/// The height of `rows` rows of the mini grid.
#[expect(clippy::cast_precision_loss, reason = "row counts are small")]
fn members_column_height(rows: usize, tile_height: f32) -> f32 {
    rows as f32 * sanitize(tile_height) + rows.saturating_sub(1) as f32 * MINI_GAP
}

/// Where the others go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Members {
    /// Not shown: nobody else, or "Hide participants".
    Hidden,
    /// In the window: a grid under the stream, `columns` wide.
    MiniGrid { columns: usize, tile: Size },
    /// Fullscreen: one row `height` high above the control bar.
    BottomRow { height: f32, tile: Size },
}

/// The geometry of the focus layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusLayout {
    /// The focused stream.
    pub main: Size,
    pub members: Members,
}

/// The focus layout in `area` (the call area; in fullscreen, the window) of a window
/// `window_height` high, with `others` tiles besides the focused stream.
#[must_use]
pub fn layout(
    area: Size,
    window_height: f32,
    fullscreen: bool,
    others: usize,
    participants_shown: bool,
) -> FocusLayout {
    let shown = others > 0 && participants_shown;
    if fullscreen {
        let row = members_row_height(area.height);
        let reserved = if shown {
            CONTROL_CLEARANCE + row + ROW_GAP
        } else {
            0.0
        };
        let inner = (row - 2.0 * ROW_PADDING_Y).max(0.0);
        FocusLayout {
            main: fit(area.width, sanitize(area.height) - reserved),
            members: if shown {
                Members::BottomRow {
                    height: row,
                    tile: Size::new(inner * ASPECT, inner),
                }
            } else {
                Members::Hidden
            },
        }
    } else {
        let members = if shown {
            mini_grid(area.width, others)
        } else {
            Members::Hidden
        };
        FocusLayout {
            main: match members {
                Members::MiniGrid { tile, .. } => expanded_main_size(area, tile.height),
                _ => main_size(area, window_height),
            },
            members,
        }
    }
}

/// The mini grid of `count` tiles in an area `width` wide: as few columns as keep the tiles
/// at most 23.75 rem.
#[expect(clippy::cast_precision_loss, reason = "column counts are small")]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a small positive column count"
)]
fn mini_grid(width: f32, count: usize) -> Members {
    let section = (MINI_SECTION_SHARE * sanitize(width)).min(MINI_SECTION_MAX);
    let wanted = ((section + MINI_GAP) / (MINI_TILE_MAX + MINI_GAP)).ceil() as usize;
    let columns = wanted.clamp(1, count.max(1));
    let tile_width =
        ((section - MINI_GAP * (columns - 1) as f32) / columns as f32).clamp(0.0, MINI_TILE_MAX);
    Members::MiniGrid {
        columns,
        tile: Size::new(tile_width, tile_width / ASPECT),
    }
}

/// The stream the call view focuses: the pinned one, while it has a tile.
#[must_use]
pub fn focused<'c>(call: &'c CallModel, state: &State) -> Option<&'c StreamTileModel> {
    let key = state.focus.as_ref()?;
    call.streams.iter().find(|tile| tile.key == *key)
}

/// What the focus layout draws large.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target<'c> {
    /// A watched stream.
    Stream(&'c StreamTileModel),
    /// A pinned participant: their camera, or their avatar.
    Participant(&'c TileModel),
}

/// What is focused, whatever the layout: the watched stream ([`focused`]) or the pinned
/// participant ([`CallModel::pinned`]); when there are both, the one pinned last
/// ([`State::sync`](super::State::sync)).
#[must_use]
pub fn target<'c>(call: &'c CallModel, state: &State) -> Option<Target<'c>> {
    let stream = focused(call, state).map(Target::Stream);
    let participant = call
        .pinned
        .as_deref()
        .and_then(|pinned| call.tiles.iter().find(|tile| tile.connection_id == pinned))
        .map(Target::Participant);
    match (stream, participant) {
        (Some(stream), Some(participant)) => Some(if state.camera_first() {
            participant
        } else {
            stream
        }),
        (stream, participant) => stream.or(participant),
    }
}

/// The tiles besides the focused one, in the grid's order. "Show non-video participants"
/// off leaves out those without a live camera, unless nobody has one
/// (`usePinnedTrackRef`'s `cameraBase`).
#[must_use]
pub fn others(call: &CallModel, focused: &Target<'_>) -> Vec<Entry> {
    let anyone = call.tiles.iter().any(grid::has_camera);
    grid::arrange(call)
        .into_iter()
        .filter(|entry| match (entry, focused) {
            (Entry::Stream(index), Target::Stream(focused)) => {
                call.streams[*index].key != focused.key
            }
            (Entry::Stream(_), Target::Participant(_)) => true,
            (Entry::Participant(index), _) => {
                let Some(tile) = call.tiles.get(*index) else {
                    return false;
                };
                if let Target::Participant(focused) = focused
                    && focused.connection_id == tile.connection_id
                {
                    return false;
                }
                call.show_non_video || !anyone || grid::has_camera(tile)
            }
        })
        .collect()
}

/// The focus layout of `call` around `focused`, without the control bar: in the window, the
/// header (a stream's), the stream or the participant and the mini grid; in fullscreen, the
/// focused tile and the members row above the bar's room. The window is `window_extra`
/// taller than the space this view gets (the 76 % rule is the window's).
pub fn view<'a>(
    call: &CallModel,
    focused: &Target<'_>,
    media: &'a media::State,
    state: &State,
    window_extra: f32,
) -> Element<'a, Message> {
    let channel_id = call.channel_id;
    let faces = super::faces(call, media);
    let others = others(call, focused);
    let tiles = call.tiles.clone();
    let streams = call.streams.clone();
    let focused: Focused = match *focused {
        Target::Stream(tile) => Focused::Stream(Box::new(tile.clone())),
        Target::Participant(tile) => Focused::Participant(
            call.tiles
                .iter()
                .position(|other| other.connection_id == tile.connection_id)
                .unwrap_or_default(),
        ),
    };
    let fullscreen = state.fullscreen;
    let hidden = state.participants_hidden;
    let bus = &media.frames;
    let told = state.on_screen.then(|| state.cameras_shown().to_vec());
    let (row_offset, body_offset) = (state.members_row_offset, state.focus_body_offset);
    responsive(move |size| {
        let header = match &focused {
            Focused::Stream(stream) if !fullscreen && !stream.own => {
                Some(header(stream, &tiles, &faces))
            }
            _ => None,
        };
        let header_room = if header.is_none() {
            0.0
        } else {
            HEADER_HEIGHT + HEADER_PADDING.top + HEADER_PADDING.bottom
        };
        let area = Size::new(size.width, (size.height - header_room).max(0.0));
        let geometry = layout(
            area,
            size.height + window_extra,
            fullscreen,
            others.len(),
            !hidden,
        );
        // The camera tiles drawn: the focused participant's, then those of the members row
        // or the mini grid on screen (spec §9; #998: not those scrolled out of view).
        let report = told.as_ref().map(|told| {
            let main = match &focused {
                Focused::Participant(index) => tiles.get(*index),
                Focused::Stream(_) => None,
            };
            let shown = match geometry.members {
                Members::Hidden => 0..0,
                Members::MiniGrid { columns, tile } => mini_grid_shown(
                    others.len(),
                    columns,
                    tile.height,
                    geometry.main.height,
                    area.height,
                    body_offset,
                ),
                Members::BottomRow { tile, .. } => {
                    members_row_shown(others.len(), tile.width, size.width, row_offset)
                }
            };
            let members: Vec<&tile::TileModel> = others[shown]
                .iter()
                .filter_map(|entry| match *entry {
                    Entry::Participant(index) => tiles.get(index),
                    Entry::Stream(_) => None,
                })
                .collect();
            let drawn = main
                .into_iter()
                .chain(members)
                .filter(|tile| tile.shows_camera())
                .map(|tile| tile.connection_id.clone())
                .collect();
            super::shown::report(drawn, told)
        });
        let tile_view = |entry: &Entry, width: f32, height: f32, radius: f32| match *entry {
            Entry::Participant(index) => {
                tiles.get(index).zip(faces.get(index)).map(|(model, face)| {
                    grid::selectable(
                        channel_id,
                        model,
                        grid::participant_in(model, face.clone(), bus, width, height, false),
                    )
                })
            }
            Entry::Stream(index) => streams
                .get(index)
                .map(|model| stream_tile::stage_tile(model, bus, width, height, radius)),
        };
        let main = match &focused {
            Focused::Stream(stream) => stream_tile::view_with_radius(
                stream,
                bus,
                geometry.main.width,
                geometry.main.height,
                0.0,
            ),
            Focused::Participant(index) => tiles.get(*index).zip(faces.get(*index)).map_or_else(
                || iced::widget::space().into(),
                |(model, face)| {
                    super::grid::participant_in(
                        model,
                        face.clone(),
                        bus,
                        geometry.main.width,
                        geometry.main.height,
                        false,
                    )
                },
            ),
        };
        let toggle = Row::new()
            .align_y(Center)
            .spacing(TOGGLE_GAP)
            .push(
                button(text("Back to grid").size(13))
                    .on_press(Message::BackToGrid(channel_id))
                    .style(palette::button::secondary),
            )
            .push((!others.is_empty()).then(|| participants_toggle(fullscreen, hidden)));
        if fullscreen {
            let row = match geometry.members {
                Members::BottomRow { height, tile } => {
                    let tiles = others
                        .iter()
                        .filter_map(|entry| {
                            tile_view(entry, tile.width, tile.height, ROW_TILE_RADIUS)
                        })
                        .fold(Row::new().spacing(ROW_GAP), Row::push);
                    let padding = members_row_padding(size.width);
                    let fits =
                        members_row_width(others.len(), tile.width) + 2.0 * padding <= size.width;
                    // `overflow-x: auto` with its scrollbar hidden: a row wider than the
                    // window scrolls, from its start.
                    let row: Element<'_, Message> = if fits {
                        container(tiles)
                            .center_x(Fill)
                            .height(height)
                            .padding(Padding::from([ROW_PADDING_Y, 0.0]))
                            .into()
                    } else {
                        scrollable(
                            container(tiles).padding(Padding::from([ROW_PADDING_Y, padding])),
                        )
                        .direction(scrollable::Direction::Horizontal(
                            scrollable::Scrollbar::hidden(),
                        ))
                        .on_scroll(|viewport| {
                            Message::MembersRowScrolled(viewport.absolute_offset().x)
                        })
                        .width(Fill)
                        .height(height)
                        .into()
                    };
                    Some(row)
                }
                _ => None,
            };
            let reserved = match geometry.members {
                Members::BottomRow { height, .. } => CONTROL_CLEARANCE + height + ROW_GAP,
                _ => 0.0,
            };
            let lower = Column::new()
                .align_x(Center)
                .spacing(ROW_GAP)
                .push(toggle)
                .push(row);
            Stack::new()
                .width(Fill)
                .height(Fill)
                .push(
                    container(main)
                        .center_x(Fill)
                        .center_y(Length::Fixed((size.height - reserved).max(0.0))),
                )
                .push(
                    container(lower)
                        .width(Fill)
                        .height(Fill)
                        .align_x(Center)
                        .align_y(Bottom)
                        .padding(Padding {
                            bottom: CONTROL_CLEARANCE,
                            ..Padding::ZERO
                        }),
                )
                .push(report)
                .into()
        } else {
            let grid = match geometry.members {
                Members::MiniGrid { columns, tile } => {
                    let mut rows = Column::new().spacing(MINI_GAP).align_x(Center);
                    for chunk in others.chunks(columns.max(1)) {
                        rows = rows.push(
                            chunk
                                .iter()
                                .filter_map(|entry| {
                                    tile_view(entry, tile.width, tile.height, MINI_TILE_RADIUS)
                                })
                                .fold(Row::new().spacing(MINI_GAP), Row::push),
                        );
                    }
                    Some(container(rows).center_x(Fill))
                }
                _ => None,
            };
            let body = Column::new()
                .width(Fill)
                .spacing(COLUMN_GAP)
                .align_x(Center)
                .push(container(main).center_x(Fill))
                .push(toggle)
                .push(grid)
                .padding(Padding {
                    bottom: COLUMN_GAP,
                    ..Padding::ZERO
                });
            Column::new()
                .width(Fill)
                .height(Fill)
                .push(header)
                .push(
                    scrollable(body).height(Fill).on_scroll(|viewport| {
                        Message::FocusBodyScrolled(viewport.absolute_offset().y)
                    }),
                )
                .push(report)
                .into()
        }
    })
    .into()
}

/// What [`view`] focuses, owned by its closure: the stream, or the index of the participant's
/// tile in [`CallModel::tiles`].
enum Focused {
    Stream(Box<StreamTileModel>),
    Participant(usize),
}

/// `StreamFocusHeaderInfo`: "{name}'s screen", the info pill without the LIVE badge, and the
/// first five spectators' avatars.
fn header<'a>(
    focused: &StreamTileModel,
    tiles: &[tile::TileModel],
    faces: &[tile::Face],
) -> Element<'a, Message> {
    let name = text(screen_title(&focused.name))
        .size(NAME_SIZE)
        .line_height(iced::Pixels(20.0))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .color(VOICE_TEXT_STRONG);
    let avatars = focused
        .spectators
        .iter()
        .take(SPECTATORS_SHOWN)
        .filter_map(|spectator| {
            let index = tiles
                .iter()
                .position(|tile| tile.user_id == spectator.user_id)?;
            faces.get(index).map(|face| face.avatar.clone())
        })
        .fold(Row::new().spacing(2.0), |row, face| {
            row.push(avatar::view_on(face, SPECTATOR_AVATAR, None, Color::BLACK))
        });
    let spectators = (!focused.spectators.is_empty()).then(|| {
        tooltip_for(
            avatars,
            &super::spectators::watching(focused.spectators.len()),
            Position::Bottom,
        )
    });
    container(
        Row::new()
            .spacing(HEADER_GAP)
            .align_y(Center)
            .height(HEADER_HEIGHT)
            .push(name)
            .push(focused.info.as_deref().map(info_pill::pill))
            .push(spectators),
    )
    .width(Fill)
    .padding(HEADER_PADDING)
    .into()
}

/// The participants toggle: in the window `.carouselToggle` (a caret), in fullscreen
/// `.focusMembersToggle` (people and a caret).
fn participants_toggle<'a>(fullscreen: bool, hidden: bool) -> Element<'a, Message> {
    let caret = if hidden {
        IconName::CaretUp
    } else {
        IconName::CaretDown
    };
    let glyph = |name: IconName| {
        svg(icons::svg(name))
            .width(TOGGLE_ICON)
            .height(TOGGLE_ICON)
            .style(|_theme: &Theme, _| svg::Style {
                color: Some(VOICE_TEXT_STRONG),
            })
    };
    let face: Element<'a, Message> = if fullscreen {
        container(
            Row::new()
                .spacing(TOGGLE_GAP)
                .align_y(Center)
                .push(glyph(IconName::UsersBold))
                .push(glyph(caret)),
        )
        .center_y(Fill)
        .into()
    } else {
        container(glyph(caret)).center(Fill).into()
    };
    let (width, height, radius) = if fullscreen {
        (Length::Shrink, TOGGLE_HEIGHT, TOGGLE_HEIGHT / 2.0)
    } else {
        (
            Length::Fixed(CAROUSEL_TOGGLE),
            CAROUSEL_TOGGLE,
            CAROUSEL_RADIUS,
        )
    };
    let button = button(face)
        .width(width)
        .height(height)
        .padding(Padding {
            left: if fullscreen { TOGGLE_PADDING_X } else { 0.0 },
            right: if fullscreen { TOGGLE_PADDING_X } else { 0.0 },
            ..Padding::ZERO
        })
        .on_press(Message::ToggleParticipants)
        .style(move |_theme: &Theme, status| button::Style {
            // `.focusMembersToggle:hover { background: #111 }`.
            background: Some(
                if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                    palette::voice_call::MATERIAL_HOVER
                } else {
                    Color::BLACK
                }
                .into(),
            ),
            border: border::rounded(radius).width(1.0).color(VOICE_HUD_BORDER),
            shadow: hud_shadow(),
            text_color: VOICE_TEXT_STRONG,
            ..button::Style::default()
        });
    tooltip_for(
        button,
        participants_label(fullscreen, hidden),
        Position::Top,
    )
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_grid_keeps_tiles_small() {
        let Members::MiniGrid { columns, tile } = mini_grid(1280.0, 3) else {
            panic!("a mini grid");
        };
        assert_eq!(columns, 3);
        assert!((tile.width - MINI_TILE_MAX).abs() < f32::EPSILON);
        let Members::MiniGrid { columns, tile } = mini_grid(500.0, 3) else {
            panic!("a mini grid");
        };
        assert_eq!(columns, 2);
        assert!(tile.width < MINI_TILE_MAX);
        assert!(matches!(
            mini_grid(f32::NAN, 2),
            Members::MiniGrid { columns: 1, .. }
        ));
    }
}
