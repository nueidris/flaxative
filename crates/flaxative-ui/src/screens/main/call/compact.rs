//! A compact call above its chat: active shares above the participant avatars, then the
//! control bar. The DM banner uses the same stream stage.
//! (`fork:fluxer_app/src/features/voice/components/{CompactVoiceCallView.module.css,compact_voice_call_view/CompactVoiceCallViewInner.tsx}`,
//! the audio-only layout: `.audioAvatarList`).

use flaxative_core::theme_css::Part;
use iced::widget::tooltip::Position;
use iced::widget::{Row, column, container, responsive, scrollable};
use iced::{Center, Fill, Length, Padding};

use super::tile::TileModel;
use super::{CallModel, Message, VOICE_SURFACE_0, control_bar};
use crate::Element;
use crate::widgets::avatar;
use crate::widgets::panel::panel;
use crate::widgets::speaking_ring::{ring_width, speaking_ring};
use crate::widgets::tooltip::tooltip_for;

/// `--compact-call-height` defaults to 320 px.
pub const HEIGHT: f32 = 320.0;
/// `.audioAvatarList`: `clamp(44px, min(width, content height) × 0.18, 88px)`.
const AVATAR_SHARE: f32 = 0.18;
const AVATAR_RANGE: (f32, f32) = (44.0, 88.0);
/// `--voice-participant-avatar-gap: clamp(8px, height × 0.024, 16px)`.
const AVATAR_GAP: f32 = 8.0;
/// `--compact-call-control-padding-top`/`-bottom`: `clamp(16px, 4 %, 24px)` at 320 px.
const BAR_PADDING: f32 = 16.0;
/// A 16:9 live-share tile above the participant row.
const STREAM_TILE_WIDTH: f32 = 256.0;
const STREAM_TILE_HEIGHT: f32 = STREAM_TILE_WIDTH * 9.0 / 16.0;
const STREAM_GAP: f32 = 8.0;
const AVATAR_STAGE_HEIGHT: f32 = 72.0;

/// The avatars' edge in a compact view `width` wide.
#[must_use]
pub fn avatar_size(width: f32) -> f32 {
    let (low, high) = AVATAR_RANGE;
    (width.min(HEIGHT) * AVATAR_SHARE).clamp(low, high)
}

/// The compact view of `call`, [`HEIGHT`] high.
pub fn view<'a>(call: &CallModel, media: &'a super::super::media::State) -> Element<'a, Message> {
    let tiles: Vec<(TileModel, super::tile::Face)> = call
        .tiles
        .iter()
        .cloned()
        .zip(super::faces(call, media))
        .collect();
    let avatars = iced::widget::responsive(move |size| {
        let edge = avatar_size(size.width);
        let row = tiles.iter().fold(
            Row::new().spacing(AVATAR_GAP + ring_width(edge) * 2.0),
            |row, (tile, source)| {
                row.push(face(&tile.name, source.avatar.clone(), tile.speaking, edge))
            },
        );
        container(row).center(Fill).into()
    });
    let controls = container(control_bar::view(&call.controls))
        .center_x(Fill)
        .padding(Padding {
            top: BAR_PADDING,
            bottom: BAR_PADDING,
            ..Padding::ZERO
        });
    let content = if let Some(stage) = stream_stage(&call.streams, media) {
        column![
            stage,
            container(avatars).width(Fill).height(AVATAR_STAGE_HEIGHT),
            controls,
        ]
    } else {
        column![container(avatars).width(Fill).height(Fill), controls]
    };
    // Preserve the native CSS surface; audio-only calls keep the old layout.
    panel(
        Part::CompactCall,
        |_theme| container::Style {
            background: Some(VOICE_SURFACE_0.into()),
            ..container::Style::default()
        },
        content.width(Fill).height(HEIGHT),
    )
}

/// The same stream tile, watch actions and frame bus as the full call. No placeholder row
/// when there are no shares. Used by the actual DM banner as well as compact call layout.
pub(crate) fn stream_stage<'a>(
    streams: &[super::stream_tile::StreamTileModel],
    media: &'a super::super::media::State,
) -> Option<Element<'a, Message>> {
    if streams.is_empty() {
        return None;
    }
    let streams = streams.to_vec();
    let stage = responsive(move |size| {
        let width = STREAM_TILE_WIDTH.min((size.width - 16.0).max(1.0));
        let height = width * 9.0 / 16.0;
        let tiles = streams.iter().fold(
            Row::new().spacing(STREAM_GAP),
            |row, tile| row.push(super::stream_tile::view(tile, &media.frames, width, height)),
        );
        scrollable(container(tiles).height(height))
            .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::hidden()))
            .width(Fill)
            .height(Length::Fixed(STREAM_TILE_HEIGHT))
            .into()
    });
    Some(container(stage).width(Fill).height(STREAM_TILE_HEIGHT).into())
}

fn face<'a>(name: &str, source: avatar::Source, speaking: bool, edge: f32) -> Element<'a, Message> {
    let avatar = speaking_ring(
        avatar::view_on(source, edge, None, VOICE_SURFACE_0),
        edge,
        speaking,
    );
    tooltip_for(avatar, name, Position::Top).into()
}

/// A row of still participant faces, reusing the compact stage's avatar sizing and widgets.
pub(super) fn preview_faces<'a>(faces: Vec<(String, avatar::Source)>) -> Element<'a, Message> {
    if faces.is_empty() {
        return iced::widget::text("No one is in voice")
            .color(super::VOICE_TEXT_MUTED)
            .into();
    }
    let strip = responsive(move |size| {
        let edge = avatar_size(size.width);
        let avatars = faces.iter().fold(
            Row::new().spacing(AVATAR_GAP + ring_width(edge) * 2.0),
            |row, (name, source)| {
                row.push(
                    column![
                        face(name, source.clone(), false, edge),
                        iced::widget::text(name.clone())
                            .size(12)
                            .color(super::VOICE_TEXT_STRONG)
                    ]
                    .align_x(Center)
                    .spacing(4),
                )
            },
        );
        scrollable(container(avatars).padding(4))
            .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::hidden()))
            .width(Fill)
            .height(Length::Fixed(edge + 42.0))
            .into()
    });
    container(strip).width(Fill).height(120.0).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::main::call::stream_tile::{Overlay, StreamTileModel};

    fn share(overlay: Overlay) -> StreamTileModel {
        use flaxative_video::VideoKey;
        use fluxer_proto::{Snowflake, stream::StreamKey};
        let key = StreamKey::new(Some(Snowflake(1)), Some(Snowflake(2)), "remote-connection");
        let video = match &overlay {
            Overlay::Watch { .. } => Some(VideoKey::Preview { stream_key: key.to_string() }),
            Overlay::None | Overlay::Buffering | Overlay::Ended | Overlay::Failed { .. } =>
                Some(VideoKey::Remote { sid: "remote-track".to_owned() }),
            _ => None,
        };
        StreamTileModel {
            key,
            user_id: Snowflake(3),
            name: "Remote participant".to_owned(),
            own: false,
            overlay,
            video,
            info: None,
            spectators: Vec::new(),
            audio: None,
            watched: 1,
            details: None,
            details_open: false,
        }
    }

    #[test]
    fn active_watched_ended_and_multiple_shares_keep_the_compact_stream_stage() {
        let media = super::super::super::media::State::default();
        let mut streams = Vec::new();
        assert!(stream_stage(&streams, &media).is_none());
        streams.push(share(Overlay::Watch { can_add: false }));
        assert!(stream_stage(&streams, &media).is_some());
        streams[0] = share(Overlay::None);
        assert!(matches!(streams[0].video.as_ref(), Some(flaxative_video::VideoKey::Remote { .. })));
        assert!(stream_stage(&streams, &media).is_some());
        streams[0] = share(Overlay::Ended);
        streams.push(share(Overlay::Buffering));
        assert!(stream_stage(&streams, &media).is_some());
    }

    #[test]
    fn avatars_scale_with_the_width() {
        assert!((avatar_size(1000.0) - 57.6).abs() < 1e-3);
        assert!((avatar_size(200.0) - 44.0).abs() < 1e-3);
    }
}
