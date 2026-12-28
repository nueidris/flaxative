//! The grid of tiles (`fork:fluxer_app/src/features/voice/components/{VoiceGridLayout.tsx,VoiceGridLayoutMetrics.ts}`).
//!
//! [`metrics`] is the original's `resolveVoiceGridPackedLayoutMetrics`: of every column
//! count, the one whose 16:9 tiles are the largest, with as many tiles as fit at the
//! minimum tile size; the rest are left out, as the original does. [`view`] lays the tiles
//! out in the space it gets, each screen share's tile right after its sharer's
//! ([`arrange`]); stream tiles count in the sizing like any other. A single tile has no
//! minimum size (`[data-tile-count='1']`): it always shows, as large as fits at 16:9.
//!
//! "Show non-video participants" off keeps the tiles whose camera is live (Camera spec
//! §10.3, row 40): the room's camera publication, not muted, or the voice state while the
//! room has not said ([`has_camera`], from the store's `tile_camera`). A right-click on a
//! participant's tile opens their participant menu ([`participant`]).

use flaxative_core::voice::camera::ConnectionRef;
use flaxative_video::FrameBus;
use fluxer_proto::Snowflake;
use iced::widget::{Column, Row, Stack, container, responsive};
use iced::{Center, Fill, Padding, Size};

use super::tile::{self, TileCamera, TileModel};
use super::{CallModel, Message, stream_tile};
use crate::Element;
use crate::screens::main::screenshare::on_right_press;

/// `VOICE_GRID_TILE_ASPECT_RATIO`.
const ASPECT: f32 = 16.0 / 9.0;
/// `VOICE_GRID_DEFAULT_GAP_PX`, `_SIDE_PADDING_PX`, `_VERTICAL_PADDING_PX`.
const DEFAULT_GAP: f32 = 12.0;
const DEFAULT_SIDE_PADDING: f32 = 12.0;
const DEFAULT_VERTICAL_PADDING: f32 = 14.0;
/// `VOICE_GRID_MIN_TILE_WIDTH_PX`; the height follows at 16:9.
const MIN_TILE_WIDTH: f32 = 220.0;
/// `VOICE_GRID_COMPACT_MIN_TILE_WIDTH_PX`.
const COMPACT_MIN_TILE_WIDTH: f32 = 148.0;

/// How the tiles are laid out in a viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GridMetrics {
    pub columns: usize,
    pub rows: usize,
    /// Between tiles, both ways.
    pub gap: f32,
    /// Left and right of the grid.
    pub side_padding: f32,
    /// Above and below the grid.
    pub vertical_padding: f32,
    pub tile_width: f32,
    pub tile_height: f32,
    /// How many of the tiles are shown: the first ones.
    pub visible: usize,
}

/// `clamp` of the original's `SliderMath`.
fn clamp(value: f32, min: f32, max: f32) -> f32 {
    value.max(min).min(max)
}

fn sanitize(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// `getVoiceGridGap`.
fn gap(count: usize, compact: bool, height: f32) -> f32 {
    match count {
        40.. => 4.0,
        24.. if compact => 5.0,
        24.. => 6.0,
        12.. if compact => 6.0,
        12.. => 8.0,
        6.. => 10.0,
        _ if compact => clamp(height * 0.024, 6.0, 10.0),
        _ => DEFAULT_GAP,
    }
}

/// `getVoiceGridPadding`: (side, vertical).
fn padding(width: f32, height: f32, compact: bool) -> (f32, f32) {
    let side = if compact {
        clamp(height * 0.02, 6.0, 12.0)
    } else if width <= 419.0 {
        6.0
    } else if width <= 759.0 {
        8.0
    } else {
        DEFAULT_SIDE_PADDING
    };
    let vertical = if compact {
        clamp(height * 0.018, 5.0, 10.0)
    } else if height <= 359.0 {
        8.0
    } else if height <= 519.0 {
        10.0
    } else {
        DEFAULT_VERTICAL_PADDING
    };
    (side, vertical)
}

/// `resolveVoiceGridLayoutMetricsForColumns`, for `count` > 0 tiles.
#[expect(
    clippy::cast_precision_loss,
    reason = "tile, column and row counts are small"
)]
fn for_columns(count: usize, size: Size, compact: bool, columns: usize) -> GridMetrics {
    let columns = columns.clamp(1, count.max(1));
    let rows = count.div_ceil(columns).max(1);
    let gap = gap(count, compact, size.height);
    let (side_padding, vertical_padding) = padding(size.width, size.height, compact);
    let available_width = (size.width - side_padding * 2.0).max(0.0);
    let available_height = (size.height - vertical_padding * 2.0).max(0.0);
    let column_width = ((available_width - gap * (columns - 1) as f32) / columns as f32).max(0.0);
    let row_height = ((available_height - gap * (rows - 1) as f32) / rows as f32).max(0.0);
    let tile_width = column_width.min(row_height * ASPECT);
    GridMetrics {
        columns,
        rows,
        gap,
        side_padding,
        vertical_padding,
        tile_width,
        tile_height: tile_width / ASPECT,
        visible: count,
    }
}

/// How `count` tiles are laid out in a viewport of `size`; `compact` for the compact view,
/// whose tiles may be smaller.
#[must_use]
pub fn metrics(count: usize, size: Size, compact: bool) -> GridMetrics {
    let size = Size::new(sanitize(size.width), sanitize(size.height));
    let min_width = if compact {
        COMPACT_MIN_TILE_WIDTH
    } else {
        MIN_TILE_WIDTH
    };
    let min_height = min_width / ASPECT;
    // One tile has no minimum and no maximum (`[data-tile-count='1']`,
    // `VoiceGridLayout.module.css:81-97`): 16:9, `min(available width, available height ×
    // 16/9)`, centred both ways, however small the stage.
    if count == 1 {
        return for_columns(1, size, compact, 1);
    }
    for visible in (1..=count).rev() {
        let best = (1..=visible)
            .map(|columns| for_columns(visible, size, compact, columns))
            .filter(|metrics| metrics.tile_width >= min_width && metrics.tile_height >= min_height)
            .fold(None, |best: Option<GridMetrics>, metrics| match best {
                Some(best)
                    if best.tile_width * best.tile_height
                        >= metrics.tile_width * metrics.tile_height =>
                {
                    Some(best)
                }
                _ => Some(metrics),
            });
        if let Some(best) = best {
            return best;
        }
    }
    // Nobody, or not even one tile fits.
    let (side_padding, vertical_padding) = padding(size.width, size.height, compact);
    GridMetrics {
        columns: 1,
        rows: 1,
        gap: gap(count, compact, size.height),
        side_padding,
        vertical_padding,
        ..GridMetrics::default()
    }
}

/// One tile of the grid, by its index in [`CallModel::tiles`] or [`CallModel::streams`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Participant(usize),
    Stream(usize),
}

/// The order of the grid: each participant's tile, then the tiles of the screen shares of
/// that connection; shares whose sharer has no tile come last.
#[must_use]
pub fn arrange(call: &CallModel) -> Vec<Entry> {
    let mut placed = vec![false; call.streams.len()];
    let mut entries = Vec::with_capacity(call.tiles.len() + call.streams.len());
    for (index, tile) in call.tiles.iter().enumerate() {
        entries.push(Entry::Participant(index));
        for (stream_index, model) in call.streams.iter().enumerate() {
            if !placed[stream_index]
                && model.user_id == tile.user_id
                && model.key.connection_id == tile.connection_id
            {
                placed[stream_index] = true;
                entries.push(Entry::Stream(stream_index));
            }
        }
    }
    entries.extend(
        placed
            .iter()
            .enumerate()
            .filter(|(_, done)| !**done)
            .map(|(index, _)| Entry::Stream(index)),
    );
    entries
}

/// Whether the participant of `tile` has a live camera (`flaxative_core`'s `has_live_camera`,
/// which [`TileModel::camera`] follows: anything but [`TileCamera::None`]).
#[must_use]
pub fn has_camera(tile: &TileModel) -> bool {
    tile.camera != TileCamera::None
}

/// What the grid shows: [`arrange`], without the tiles of participants who have no live
/// camera while "Show non-video participants" is off (`filteredCameraTracks`,
/// `useVoiceCallTracksAndLayout.ts:337-344`); the stream tiles always stay. When that would
/// leave nothing, everyone is shown (the original shows their avatars then).
#[must_use]
pub fn shown(call: &CallModel) -> Vec<Entry> {
    let all = arrange(call);
    if call.show_non_video {
        return all;
    }
    let filtered: Vec<Entry> = all
        .iter()
        .copied()
        .filter(|entry| match *entry {
            Entry::Participant(index) => call.tiles.get(index).is_some_and(has_camera),
            Entry::Stream(_) => true,
        })
        .collect();
    if filtered.is_empty() { all } else { filtered }
}

/// A participant's tile ([`tile::view`]) that opens their participant menu on a right-click
/// (`VoiceParticipantTile`'s context menu, the `call-tile` surface).
pub fn participant<'a>(
    model: &TileModel,
    face: tile::Face,
    bus: &'a FrameBus,
    width: f32,
    height: f32,
) -> Element<'a, Message> {
    participant_in(model, face, bus, width, height, true)
}

/// [`participant`] in the grid (`grid`) or in the focus layout ([`tile::view_in`]).
pub fn participant_in<'a>(
    model: &TileModel,
    face: tile::Face,
    bus: &'a FrameBus,
    width: f32,
    height: f32,
    grid: bool,
) -> Element<'a, Message> {
    let user_id = model.user_id;
    let connection_id = model.connection_id.clone();
    on_right_press(
        tile::view_in(model, face, bus, width, height, grid),
        move |position| Message::OpenParticipantMenu {
            user_id,
            connection_id: connection_id.clone(),
            position,
        },
    )
}

/// Keep the inner camera controls and participant context menu first in event order.
pub(super) fn selectable<'a>(
    channel_id: Snowflake,
    tile: &TileModel,
    view: Element<'a, Message>,
) -> Element<'a, Message> {
    iced::widget::mouse_area(view)
        .on_press(Message::FocusParticipant {
            channel_id,
            participant: ConnectionRef {
                user_id: tile.user_id,
                connection_id: tile.connection_id.clone(),
            },
        })
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

/// The connections whose camera tiles the grid draws in a viewport of `size` (spec §9):
/// those of the tiles [`metrics`] has room for, in their order; never the own camera.
#[must_use]
pub fn shown_cameras(call: &CallModel, size: Size, compact: bool) -> Vec<String> {
    let entries = shown(call);
    let visible = metrics(entries.len(), size, compact).visible;
    cameras_of(call, &entries[..visible.min(entries.len())])
}

/// The connections of the camera tiles among `entries`.
fn cameras_of(call: &CallModel, entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|entry| match *entry {
            Entry::Participant(index) => call.tiles.get(index),
            Entry::Stream(_) => None,
        })
        .filter(|tile| tile.shows_camera())
        .map(|tile| tile.connection_id.clone())
        .collect()
}

/// The tiles of `call`, laid out by [`metrics`] in whatever space the grid gets. `faces`
/// are the participants' avatars (in [`CallModel::tiles`]' order); the stream tiles and the
/// cameras draw from `bus`. With `told` (the camera tiles the store was last told of), the
/// grid reports the camera tiles it draws ([`super::shown::report`]).
pub fn view<'a>(
    call: &CallModel,
    faces: Vec<tile::Face>,
    bus: &'a FrameBus,
    compact: bool,
    told: Option<Vec<String>>,
) -> Element<'a, Message> {
    let tiles = call.tiles.clone();
    let streams = call.streams.clone();
    let entries = shown(call);
    let call = call.clone();
    responsive(move |size| {
        let metrics = metrics(entries.len(), size, compact);
        let report = told.as_ref().map(|told| {
            let drawn = &entries[..metrics.visible.min(entries.len())];
            super::shown::report(cameras_of(&call, drawn), told)
        });
        let shown: Vec<Element<'a, Message>> = entries
            .iter()
            .take(metrics.visible)
            .filter_map(|entry| match *entry {
                Entry::Participant(index) => {
                    let tile = tiles.get(index)?;
                    Some(selectable(
                        call.channel_id,
                        tile,
                        participant(
                            tile,
                            faces.get(index)?.clone(),
                            bus,
                            metrics.tile_width,
                            metrics.tile_height,
                        ),
                    ))
                }
                Entry::Stream(index) => Some(stream_tile::stage_tile(
                    streams.get(index)?,
                    bus,
                    metrics.tile_width,
                    metrics.tile_height,
                    stream_tile::RADIUS,
                )),
            })
            .collect();
        Stack::new()
            .width(Fill)
            .height(Fill)
            .push(packed(metrics, shown))
            .push(report)
            .into()
    })
    .into()
}

/// The normal responsive stage layout, with no call or media controls before joining.
pub(super) fn preview<'a>(
    cards: Vec<(tile::PreviewParticipant, crate::widgets::avatar::Source)>,
) -> Element<'a, Message> {
    responsive(move |size| {
        let metrics = metrics(cards.len(), size, false);
        let shown = cards
            .iter()
            .take(metrics.visible)
            .map(|(participant, face)| {
                tile::preview(
                    participant,
                    face.clone(),
                    metrics.tile_width,
                    metrics.tile_height,
                )
            });
        packed(metrics, shown)
    })
    .into()
}

fn packed<'a>(
    metrics: GridMetrics,
    shown: impl IntoIterator<Item = Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut rows = Column::new().spacing(metrics.gap).align_x(Center);
    let mut row = Row::new().spacing(metrics.gap);
    let mut in_row = 0;
    for element in shown {
        row = row.push(element);
        in_row += 1;
        if in_row == metrics.columns.max(1) {
            rows = rows.push(row);
            row = Row::new().spacing(metrics.gap);
            in_row = 0;
        }
    }
    if in_row > 0 {
        rows = rows.push(row);
    }
    container(rows)
        .center(Fill)
        .padding(Padding {
            top: metrics.vertical_padding,
            bottom: metrics.vertical_padding,
            left: metrics.side_padding,
            right: metrics.side_padding,
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_like_the_original() {
        let size = Size::new(1280.0, 720.0);
        let shape = |count| {
            let metrics = metrics(count, size, false);
            (metrics.columns, metrics.rows, metrics.visible)
        };
        assert_eq!(shape(1), (1, 1, 1));
        assert_eq!(shape(2), (2, 1, 2));
        assert_eq!(shape(4), (2, 2, 4));
        assert_eq!(shape(9), (3, 3, 9));
        assert_eq!(shape(0), (1, 1, 0));
    }

    #[test]
    fn gap_and_padding_follow_count_and_size() {
        assert!((gap(3, false, 720.0) - 12.0).abs() < f32::EPSILON);
        assert!((gap(6, false, 720.0) - 10.0).abs() < f32::EPSILON);
        assert!((gap(12, true, 720.0) - 6.0).abs() < f32::EPSILON);
        assert!((gap(40, true, 720.0) - 4.0).abs() < f32::EPSILON);
        assert!((gap(2, true, 320.0) - 7.68).abs() < 1e-4);
        assert_eq!(padding(400.0, 300.0, false), (6.0, 8.0));
        assert_eq!(padding(700.0, 500.0, false), (8.0, 10.0));
        assert_eq!(padding(1000.0, 600.0, false), (12.0, 14.0));
    }

    #[test]
    fn nonsense_sizes_do_not_panic() {
        let metrics = metrics(3, Size::new(f32::NAN, -5.0), false);
        assert_eq!(metrics.visible, 0);
    }
}
