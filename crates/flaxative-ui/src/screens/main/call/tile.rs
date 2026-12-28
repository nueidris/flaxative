//! One participant's tile: the avatar on the tile surface, the speaking border, the name
//! plate with the mute and deafen icons, and the emoji of a sound they just played
//! (`fork:fluxer_app/src/features/voice/components/{VoiceParticipantTile.module.css,VoiceCallView.module.css}`,
//! `soundboard/SoundboardEffectEmoji.{tsx,module.css}`).
//!
//! A participant's tile shows their camera when it is on (Camera spec §10.2, the store's
//! [`TileCamera`]): the picture (the own one mirrored with "Mirror camera"), "Camera
//! loading", "Camera hidden" with "Show camera" on the own tile, the slashed camera over
//! the avatar when disabled locally, and the avatar with the camera icon when no frame came.
//! The plate, the speaking border and the emoji stay over it; others' tiles in the grid have
//! the "⋯" button that opens the participant menu (#998: `isGridTile && !isLocalParticipant`,
//! whether or not their camera is on)
//! (`fork:fluxer_app/src/features/voice/components/{VoiceParticipantTile.tsx,voice_participant_tile/shared.ts}`).
//! A screen share has its own tile next to it ([`super::stream_tile`]), which shares the
//! name plate.

pub use flaxative_core::voice::camera::{CameraVideoKey, TileCamera};
use flaxative_video::{FrameBus, VideoKey};
use fluxer_proto::Snowflake;
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{Row, Space, Stack, container, hover, svg, text};
use iced::{
    Bottom, Center, Color, Fill, Length, Padding, Pixels, Point, Right, Shadow, Vector, border,
};

use super::stream_tile::{OVERLAY_STRONG, feed_hidden, spinner};
use super::{Message, VOICE_HUD_BORDER, VOICE_SURFACE_0, VOICE_TEXT_STRONG};
pub use crate::screens::main::soundboard::effect::{EffectModel, Glyph};

use crate::Element;
use crate::screens::main::soundboard::effect;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::avatar;
use crate::widgets::popout;
use crate::widgets::speaking_ring::speaking_ring;
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::video::{Fit, video};
use crate::widgets::voice_state_icons::{StateIcon, Tone, VoiceStateIcons};

/// `CAMERA_BUFFERING_DESCRIPTOR`, `CAMERA_HIDDEN_DESCRIPTOR`, `SHOW_CAMERA_DESCRIPTOR`
/// (`voice_participant_tile/shared.ts`).
pub const CAMERA_LOADING: &str = "Camera loading";
pub const CAMERA_HIDDEN: &str = "Camera hidden";
pub const SHOW_CAMERA: &str = "Show camera";

/// `.lkParticipantTile { border-radius: 0.75rem }`.
const RADIUS: f32 = 12.0;
/// `--speaking-indicator-width: 0.21875rem`.
pub const SPEAKING_BORDER: f32 = 3.5;
/// `.lkParticipantMetadata { inset: 0.375rem }`.
const PLATE_INSET: f32 = 6.0;
/// `.lkParticipantMetadataItem`: `padding: 0.1875rem 0.375rem`, `border-radius: 0.5625rem`,
/// `font-size: 0.75rem`.
const PLATE_PADDING: Padding = Padding {
    top: 3.0,
    bottom: 3.0,
    left: 6.0,
    right: 6.0,
};
const PLATE_RADIUS: f32 = 9.0;
const PLATE_TEXT: f32 = 12.0;
/// `.participantMetadataLabel { gap: 0.1875rem }`.
const PLATE_GAP: f32 = 3.0;
/// `.participantIconMuted { 0.875rem }`.
const PLATE_ICON: f32 = 14.0;
/// `.tileAvatarRing`: `max(2.75rem, min(clamp(5rem, 32cq, 12rem), 100cq - 1.5rem))`.
const AVATAR_MIN: f32 = 44.0;
const AVATAR_CLAMP: (f32, f32) = (80.0, 192.0);
const AVATAR_SHARE: f32 = 0.32;
const AVATAR_MARGIN: f32 = 24.0;
/// `EMOJI_SIZE.tile` = 48, `.tile { top/right: var(--spacing-2); padding: var(--spacing-1) }`.
const EFFECT_SIZE: f32 = effect::TILE_SIZE;
const EFFECT_INSET: f32 = 8.0;
const EFFECT_PADDING: f32 = 4.0;
/// `.participantMetadataMenuButton`: 1.25 rem square, `margin-block: -0.125rem`,
/// `margin-inline: -0.1875rem 0.1875rem`, `border-radius: 0.4375rem`, its icon 0.9375 rem;
/// white at 78 %, on `#111` and white when hovered.
const MENU_BUTTON: f32 = 20.0;
const MENU_MARGIN_BLOCK: f32 = 2.0;
const MENU_MARGIN_INLINE: f32 = 3.0;
const MENU_RADIUS: f32 = 7.0;
const MENU_ICON: f32 = 15.0;
const MENU_COLOR: Color = palette::on_dark(0.78);
const MENU_HOVER_BG: Color = palette::voice_call::MATERIAL_HOVER;
/// The centre of the "⋯" button, from the tile's bottom-left corner (x right, y up).
pub const MENU_BUTTON_CENTER: Point = Point::new(
    PLATE_INSET + PLATE_PADDING.left - MENU_MARGIN_INLINE + MENU_BUTTON / 2.0,
    PLATE_INSET + PLATE_PADDING.bottom - MENU_MARGIN_BLOCK + MENU_BUTTON / 2.0,
);
/// `.videoDisabledIcon`: 1.5 rem in `--status-danger`.
const DISABLED_ICON: f32 = 24.0;
/// `FeedHiddenOverlay`'s `MonitorPlayIcon size={remFromPx(18)}`.
const SHOW_CAMERA_ICON: f32 = 18.0;
/// The widest tile that counts as small (`stream_tile`'s label metrics).
const SMALL_TILE: f32 = 230.0;
/// The game's line on the plate: muted, a size under the name.
const PLATE_ACTIVITY_TEXT: f32 = 11.0;

/// What a tile draws from the loaded images: the avatar, and the emoji of a sound the
/// participant just played. Resolved by the caller from `media::State`.
#[derive(Clone, Debug)]
pub struct Face {
    pub avatar: avatar::Source,
    pub effect: Option<Glyph>,
}

/// The emoji `tile` shows, with the images loaded so far: an animated one at its frame at
/// `elapsed`, the window's clock, while it plays.
#[must_use]
pub fn effect_glyph(
    tile: &TileModel,
    images: &crate::images::Images,
    elapsed: std::time::Duration,
) -> Option<Glyph> {
    tile.effect
        .as_ref()
        .map(|effect| effect::resolve(effect, images, elapsed))
}

/// One tile: one connection in the channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileModel {
    pub user_id: Snowflake,
    pub connection_id: String,
    pub name: String,
    /// The user's avatar in the guild (`VoiceParticipantTile.tsx:985-999`).
    pub avatar: flaxative_core::Avatar,
    /// The colour behind the avatar, `0xRRGGBB` before it is dimmed
    /// (`getPlaceholderAvatarColor`, `flaxative_core::selectors::profile::placeholder_avatar_color`;
    /// #212): drawn as [`placeholder_background`].
    pub placeholder: u32,
    /// Shown speaking: never while muted, deafened or suppressed.
    pub speaking: bool,
    pub icons: VoiceStateIcons,
    /// The tile of this client's own connection.
    pub current_user: bool,
    pub effect: Option<EffectModel>,
    /// What the tile shows of the participant's camera (`flaxative_core`'s `tile_camera`).
    pub camera: TileCamera,
    /// The game the participant is shown playing (Game activity spec §9.1): a second, muted
    /// line under the plate's name, on tiles wide enough ([`shows_activity`]).
    pub activity: Option<String>,
    /// The video the info mark opens the stream details of (#1166): the camera shown.
    pub details: Option<flaxative_core::voice::details::DetailsTarget>,
    /// That panel is open: the mark stays shown.
    pub details_open: bool,
}

/// A participant seen before joining, from the gateway only. No room, camera, stream,
/// speaking or menu state is needed to draw the avatar card.
pub(in crate::screens::main) struct PreviewParticipant {
    pub name: String,
    pub avatar: flaxative_core::Avatar,
    pub placeholder: u32,
    pub icons: VoiceStateIcons,
}

/// The normal avatar tile surface and nameplate, without any call actions.
pub(super) fn preview<'a>(
    participant: &PreviewParticipant,
    face: avatar::Source,
    width: f32,
    height: f32,
) -> Element<'a, Message> {
    let background = placeholder_background(participant.placeholder);
    let icons = plate_icons(participant.icons);
    frame(width, height)
        .push(avatar_surface(face, width, height, false, background))
        .push(plate_position(name_plate(&participant.name, &icons)))
        .into()
}

impl TileModel {
    /// Whether the call view counts this tile among the camera tiles it shows (spec §9):
    /// a camera on, someone else's (the own camera is local).
    #[must_use]
    pub fn shows_camera(&self) -> bool {
        !self.current_user && self.camera != TileCamera::None
    }
}

/// Whether a tile `width` wide carries the plate's second line (the game): not on the small
/// tiles, where the stream tile's label shrinks too (`stream_tile`'s `small`, 230 px).
#[must_use]
pub fn shows_activity(width: f32) -> bool {
    width > SMALL_TILE
}

/// `AVATAR_BACKGROUND_DIM_AMOUNT` of `ColorUtils.ts`.
pub const PLACEHOLDER_DIM: f32 = 0.12;

/// `dimColor(placeholderColor)` (`VoiceParticipantTile.tsx:640-654`, `ColorUtils.ts:73-113`):
/// the tile's background behind the avatar, each channel of `rgb` (`0xRRGGBB`) times
/// 1 − [`PLACEHOLDER_DIM`], rounded (#212).
#[must_use]
pub fn placeholder_background(rgb: u32) -> Color {
    let channel = |shift: u32| {
        let value = f32::from(u8::try_from((rgb >> shift) & 0xFF).unwrap_or(0));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to 0..=255"
        )]
        let dimmed = (value * (1.0 - PLACEHOLDER_DIM)).round().clamp(0.0, 255.0) as u32;
        dimmed << shift
    };
    palette::server_color(channel(16) | channel(8) | channel(0))
}

/// The avatar's edge on a tile of `width` × `height`.
#[must_use]
pub fn avatar_size(width: f32, height: f32) -> f32 {
    let (low, high) = AVATAR_CLAMP;
    let preferred = (width.min(height) * AVATAR_SHARE).clamp(low, high);
    preferred
        .min(width - AVATAR_MARGIN)
        .min(height - AVATAR_MARGIN)
        .max(AVATAR_MIN)
}

/// The tile of `tile`, `width` × `height` logical pixels, with `face` as the avatar and
/// the effect's emoji (resolved by the caller from the loaded images; the avatar plays
/// while the user speaks), and its camera's picture from `bus`.
pub fn view<'a>(
    tile: &TileModel,
    face: Face,
    bus: &'a FrameBus,
    width: f32,
    height: f32,
) -> Element<'a, Message> {
    view_in(tile, face, bus, width, height, true)
}

/// [`view`] in the grid (`grid`, `presentation === 'grid'`: others' tiles have the "⋯"
/// button) or in the focus layout (the focused tile and the members row: no button).
pub fn view_in<'a>(
    tile: &TileModel,
    face: Face,
    bus: &'a FrameBus,
    width: f32,
    height: f32,
    grid: bool,
) -> Element<'a, Message> {
    let speaking = tile.speaking;
    let background = placeholder_background(tile.placeholder);
    let Face {
        avatar: face,
        effect: glyph,
    } = face;
    // The avatar's own border is the speaking one; over a picture or a frame the border is
    // drawn on top of it.
    let (surface, border_on_top): (Element<'a, Message>, bool) = match &tile.camera {
        TileCamera::Video { key, mirrored } => (picture(bus, key, *mirrored), true),
        TileCamera::Loading => (
            tooltip_for(
                spinner(width, height, RADIUS),
                CAMERA_LOADING,
                Position::FollowCursor,
            )
            .into(),
            true,
        ),
        TileCamera::Hidden => (
            feed_hidden(
                CAMERA_HIDDEN,
                (IconName::MonitorPlay, SHOW_CAMERA_ICON),
                SHOW_CAMERA,
                Message::ShowOwnCamera,
                RADIUS,
            ),
            true,
        ),
        // The overlay dims the avatar, not the tile's border.
        TileCamera::DisabledLocally => (
            Stack::new()
                .push(avatar_surface(face, width, height, speaking, background))
                .push(disabled_overlay())
                .into(),
            true,
        ),
        TileCamera::None | TileCamera::Unavailable => (
            avatar_surface(face, width, height, speaking, background),
            false,
        ),
    };
    let ring = (border_on_top && speaking).then(|| {
        container(Space::new())
            .width(Fill)
            .height(Fill)
            .style(|theme: &Theme| container::Style {
                border: border::rounded(RADIUS)
                    .width(SPEAKING_BORDER)
                    .color(theme.colors().status_online),
                ..container::Style::default()
            })
    });

    let mut icons = plate_icons(tile.icons);
    if tile.camera == TileCamera::Unavailable {
        // No picture came: the sidebar's camera icon says the camera is on (spec §8.2).
        icons.push((IconName::VideoCamera, Tone::Muted));
    }
    // `isGridTile && !isLocalParticipant`: others' tiles of the grid.
    let menu =
        (grid && !tile.current_user).then(|| menu_button(tile.user_id, tile.connection_id.clone()));
    let activity = tile.activity.as_deref().filter(|_| shows_activity(width));
    let plate = plate_position(plate_with_menu(&tile.name, activity, &icons, menu));

    // `.effect { pointer-events: none }`: the badge's `title` never shows, so no tooltip.
    let effect = tile.effect.as_ref().zip(glyph).map(|(_, glyph)| {
        container(effect_badge(glyph))
            .width(Fill)
            .height(Fill)
            .padding(EFFECT_INSET)
            .align_x(Right)
    });

    let tile_view: Element<'a, Message> = frame(width, height)
        .push(surface)
        .push(ring)
        .push(plate)
        .push(effect)
        .into();
    // The info mark, top left (#1166): on hover, or always while its panel is open.
    match &tile.details {
        Some(target) => {
            let mark = container(super::stream_details::mark(target, Message::Details))
                .width(Fill)
                .height(Fill)
                .padding(PLATE_INSET);
            if tile.details_open {
                Stack::new().push(tile_view).push(mark).into()
            } else {
                hover(tile_view, mark)
            }
        }
        None => tile_view,
    }
}

/// The common tile frame and nameplate position, also used by read-only cards.
fn frame<'a>(width: f32, height: f32) -> Stack<'a, Message, Theme> {
    Stack::new()
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
}

fn plate_position<'a>(plate: Element<'a, Message>) -> Element<'a, Message> {
    container(plate)
        .width(Fill)
        .height(Fill)
        .padding(PLATE_INSET)
        .align_bottom(Fill)
        .into()
}

/// The avatar on the tile surface, the participant's dimmed colour (`.lkParticipantPlaceholder`
/// with its `placeholderStyle`, #212), with the speaking ring and border.
fn avatar_surface<'a>(
    face: avatar::Source,
    width: f32,
    height: f32,
    speaking: bool,
    background: Color,
) -> Element<'a, Message> {
    let size = avatar_size(width, height);
    let face = speaking_ring(
        avatar::view_on(face, size, None, background),
        // At least 44 px: the ring is its widest, the CSS's 3 px.
        size,
        speaking,
    );
    container(face)
        .center_x(Length::Fixed(width))
        .center_y(Length::Fixed(height))
        .style(move |theme: &Theme| container::Style {
            background: Some(background.into()),
            border: border::rounded(RADIUS)
                .width(if speaking { SPEAKING_BORDER } else { 0.0 })
                .color(theme.colors().status_online),
            ..container::Style::default()
        })
        .into()
}

/// The frame bus key of a camera picture.
#[must_use]
pub fn video_key(key: &CameraVideoKey) -> VideoKey {
    match key {
        CameraVideoKey::LocalCamera => VideoKey::LocalCamera,
        CameraVideoKey::Remote { sid } => VideoKey::Remote { sid: sid.clone() },
    }
}

/// `<VideoTrack>`: the camera's picture, `object-fit: contain` on `--voice-surface-0`,
/// flipped by the widget when `mirrored` (`.mirroredVideo { transform: scaleX(-1) }`).
fn picture<'a>(bus: &'a FrameBus, key: &CameraVideoKey, mirrored: bool) -> Element<'a, Message> {
    container(video(bus, video_key(key), Fit::Contain).mirrored(mirrored))
        .width(Fill)
        .height(Fill)
        .clip(true)
        .style(|_theme: &Theme| container::Style {
            background: Some(VOICE_SURFACE_0.into()),
            border: border::rounded(RADIUS),
            ..container::Style::default()
        })
        .into()
}

/// `.videoDisabledOverlay`: `--voice-overlay-strong` over the avatar, the slashed camera
/// in `--status-danger` in the middle.
fn disabled_overlay<'a>() -> Element<'a, Message> {
    container(
        svg(icons::svg(IconName::VideoCameraSlash))
            .width(DISABLED_ICON)
            .height(DISABLED_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().status_danger),
            }),
    )
    .center(Fill)
    .style(|_theme: &Theme| container::Style {
        background: Some(OVERLAY_STRONG.into()),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    })
    .into()
}

/// `.participantMetadataMenuButton`: "⋯", which opens the participant menu under it.
fn menu_button<'a>(user_id: Snowflake, connection_id: String) -> Element<'a, Message> {
    let face = |background: Option<Color>, color: Color| {
        container(
            svg(icons::svg(IconName::DotsThree))
                .width(MENU_ICON)
                .height(MENU_ICON)
                .style(move |_theme: &Theme, _| svg::Style { color: Some(color) }),
        )
        .center(Length::Fixed(MENU_BUTTON))
        .style(move |_theme: &Theme| container::Style {
            background: background.map(Into::into),
            border: border::rounded(MENU_RADIUS),
            ..container::Style::default()
        })
    };
    popout::trigger(
        hover(
            face(None, MENU_COLOR),
            face(Some(MENU_HOVER_BG), VOICE_TEXT_STRONG),
        ),
        move |bounds| Message::OpenParticipantMenu {
            user_id,
            connection_id: connection_id.clone(),
            position: Point::new(bounds.x, bounds.y + bounds.height),
        },
    )
}

/// The name plate with the "⋯" button first when there is one: the button overflows the
/// plate's padding by its negative margins, as the original's does.
fn plate_with_menu<'a>(
    name: &str,
    activity: Option<&str>,
    icons: &[(IconName, Tone)],
    menu: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let Some(menu) = menu else {
        return plate_frame(plate_content(name, activity, icons), PLATE_PADDING);
    };
    plate_frame(
        Row::new()
            .align_y(Center)
            .push(container(menu).padding(Padding {
                right: MENU_MARGIN_INLINE,
                ..Padding::ZERO
            }))
            .push(plate_content(name, activity, icons)),
        Padding {
            top: PLATE_PADDING.top - MENU_MARGIN_BLOCK,
            bottom: PLATE_PADDING.bottom - MENU_MARGIN_BLOCK,
            left: PLATE_PADDING.left - MENU_MARGIN_INLINE,
            right: PLATE_PADDING.right,
        },
    )
}

/// `.lkParticipantMetadataItem`: the state icons, then the name, on black.
pub(super) fn name_plate<'a, M: 'a>(name: &str, icons: &[(IconName, Tone)]) -> Element<'a, M> {
    plate_frame(plate_content(name, None, icons), PLATE_PADDING)
}

/// The state icons, then the name, with the game under it when there is one.
fn plate_content<'a, M: 'a>(
    name: &str,
    activity: Option<&str>,
    icons: &[(IconName, Tone)],
) -> Row<'a, M, Theme> {
    let icons = icons.iter().copied().fold(
        Row::new().spacing(PLATE_GAP).align_y(Center),
        |row, (icon, tone)| {
            row.push(
                svg(icons::svg(icon))
                    .width(PLATE_ICON)
                    .height(PLATE_ICON)
                    .style(move |theme: &Theme, _| svg::Style {
                        color: Some(match tone {
                            Tone::Muted => theme.colors().text_primary_muted,
                            Tone::GuildAction => theme.colors().status_danger,
                        }),
                    }),
            )
        },
    );
    let name = text(name.to_owned())
        .size(PLATE_TEXT)
        .line_height(Pixels(PLATE_TEXT * 1.2))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .color(VOICE_TEXT_STRONG);
    let name: Element<'a, M> = match activity {
        Some(game) => iced::widget::column![
            name,
            text(game.to_owned())
                .size(PLATE_ACTIVITY_TEXT)
                .line_height(Pixels(PLATE_ACTIVITY_TEXT * 1.2))
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        ]
        .into(),
        None => name.into(),
    };
    icons
        .push(container(name).padding(Padding {
            left: PLATE_GAP,
            ..Padding::ZERO
        }))
        .align_y(Bottom)
}

/// The plate's black rounded box around `content`.
fn plate_frame<'a, M: 'a>(content: impl Into<Element<'a, M>>, padding: Padding) -> Element<'a, M> {
    container(content)
        .padding(padding)
        .clip(true)
        .style(|_theme: &Theme| container::Style {
            background: Some(Color::BLACK.into()),
            border: border::rounded(PLATE_RADIUS)
                .width(1.0)
                .color(VOICE_HUD_BORDER),
            shadow: Shadow {
                color: palette::shadow(0.18),
                offset: Vector::new(0.0, 2.0),
                blur_radius: 6.0,
            },
            ..container::Style::default()
        })
        .into()
}

/// The microphone and speaker icons of the plate; camera and stream have no tile icon in
/// an audio-only call.
fn plate_icons(icons: VoiceStateIcons) -> Vec<(IconName, Tone)> {
    icons
        .shown()
        .into_iter()
        .filter_map(|icon| match icon {
            StateIcon::Microphone(tone) => Some((IconName::MicrophoneSlash, tone)),
            StateIcon::Speaker(tone) => Some((IconName::SpeakerSlash, tone)),
            StateIcon::Camera | StateIcon::Live => None,
        })
        .collect()
}

/// `.tile`: the emoji in a round badge of `--background-primary` at 70 %.
fn effect_badge<'a, M: 'a>(glyph: Glyph) -> Element<'a, M> {
    container(effect::view(glyph, EFFECT_SIZE))
        .padding(EFFECT_PADDING)
        .style(|theme: &Theme| {
            let primary = theme.colors().background_primary;
            container::Style {
                background: Some(Color { a: 0.7, ..primary }.into()),
                border: border::rounded(EFFECT_SIZE),
                shadow: Shadow {
                    color: palette::shadow(0.35),
                    offset: Vector::new(0.0, 2.0),
                    blur_radius: 6.0,
                },
                ..container::Style::default()
            }
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_follows_the_tile() {
        // 32 % of the smaller side, between 80 and 192.
        assert!((avatar_size(1230.0, 692.0) - 192.0).abs() < 1e-3);
        assert!((avatar_size(604.0, 340.0) - 108.8).abs() < 1e-3);
        assert!((avatar_size(220.0, 123.75) - 80.0).abs() < 1e-3);
        // Never under 44, even on a sliver.
        assert!((avatar_size(50.0, 20.0) - 44.0).abs() < 1e-3);
    }

    #[test]
    fn plate_shows_mute_and_deafen_only() {
        let icons = VoiceStateIcons {
            camera: true,
            self_mute: true,
            server_deaf: true,
            live: true,
            ..VoiceStateIcons::default()
        };
        assert_eq!(
            plate_icons(icons),
            [
                (IconName::MicrophoneSlash, Tone::Muted),
                (IconName::SpeakerSlash, Tone::GuildAction),
            ]
        );
    }
}
