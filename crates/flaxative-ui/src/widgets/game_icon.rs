//! A game's square picture tile (game icons spec §7.3, client plan Decision 5, and the
//! larger tile of #1523): the picture the server cut from the game's Steam cover, or the
//! game's 32 px Steam icon drawn enlarged, or a controller glyph on a plain tile when there is
//! neither (a game added by hand, a Steam game without an icon, while the picture loads,
//! after it failed).
//!
//! Which picture ([`GameIconSlot::shown`]): the cover when the activity has one and it has
//! loaded; while the cover loads, the glyph tile; once the cover failed or was refused, the
//! icon (asked for only then, [`GameIconSlot::wanted`]), else the glyph. Without a cover (an
//! older server) the icon, enlarged with linear filtering. The tile has the same size from
//! the first frame whatever it shows, so nothing moves when a picture arrives.
//!
//! Three places draw it: the member list's Activity cards (game icons spec §7.8, at
//! [`GameIconSize::Activity`], as tall as the card's three lines, at the card's right end; the
//! glyph tile on a server without game icons), on a server that advertises game icons
//! (`Session::game_icons`), the profile popout's and modal's "Playing" card, at
//! [`GameIconSize::Card`], and the sidebar's voice rows (§7.9, Charles 2026-11-29), at
//! [`GameIconSize::VoiceRow`]: an 18 px circle left of the state icons, the game's name as its
//! tooltip, the icon before the cover there ([`GameIconSize::icon_first`]), and the bare
//! controller glyph without a picture (on a server without game icons too). Everywhere else
//! (the DM list, friends, call tiles, the own user-area line) keeps the controller glyph it
//! always had (spec §11 D3). The tile has no accessible text of its own: the game's name is
//! next to it, or its tooltip.

use flaxative_core::App;
use fluxer_proto::models::GameIcon;
use iced::widget::image::{FilterMethod, Handle};
use iced::widget::{Space, Stack, container, image, svg};
use iced::{ContentFit, Length, border};
use url::Url;

use crate::Element;
use crate::images::{ImageState, RestrictedKind};
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};

/// The `size` a cover picture is asked for (#1523), the same for the Activity card and the
/// profile card: the proxy's largest, 128 (twice the profile card's 64 px), so each game's
/// cover is one download and one cache entry, and a profile opened from a card shows it at
/// once.
pub const COVER_REQUEST: u32 = 128;
/// The `size` both ask for the icon when there is no cover: its largest
/// (`media_urls::GAME_ICON_MAX_SIZE`; Steam's source is 32 px, so it is drawn enlarged).
pub const ICON_REQUEST: u32 = flaxative_core::media_urls::GAME_ICON_MAX_SIZE;
/// The picture's 1 px inner border, in `border_color` at this alpha, so a white or black
/// icon keeps its edge on either theme (spec §7.3).
pub const BORDER_ALPHA: f32 = 0.4;
/// How much of `border_color_hover` (`hsla(258, 10%, 50%, 0.3)` in Dark) the glyph tile's
/// 1 px edge takes in the dark themes: the whole of it.
pub const GLYPH_EDGE_ALPHA: f32 = 1.0;

/// Where the tile is drawn, which sets its size, corner radius and glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GameIconSize {
    /// The profile popout's and modal's "Playing" card: 64 px, radius 8, a 34 px glyph, left
    /// of the card's name and time. The member row's 40 px tile of #1523 is gone (§7.8).
    Card,
    /// The member list's Activity card (§7.8; Charles 2026-11-29: "tighter text with the icon
    /// scaled to whatever space it has"): a square as tall as the card's three lines
    /// (`member_list::CARD_TEXT_HEIGHT`, 48 px), radius 6, a 26 px glyph (the profile card's
    /// 34 px scaled), at the card's right end.
    Activity,
    /// The sidebar's voice rows (§7.9; Charles 2026-11-29: "in a voice channel, instead of
    /// having the name of the game show, we should only show the icon like on discord"): an
    /// 18 px circle (radius 9) left of the state icons, the game's icon before its cover (the
    /// 32 px Steam icon is made for small sizes), and without a picture the bare 16 px
    /// controller in the muted colour (no tile under it: an 18 px disc around a 12 px glyph
    /// reads as a smudge).
    VoiceRow,
}

impl GameIconSize {
    /// The tile's side, in logical pixels.
    #[must_use]
    pub const fn edge(self) -> f32 {
        match self {
            Self::Card => 64.0,
            Self::Activity => crate::screens::main::member_list::CARD_TEXT_HEIGHT,
            Self::VoiceRow => 18.0,
        }
    }

    /// The tile's corner radius.
    #[must_use]
    pub const fn radius(self) -> f32 {
        match self {
            Self::Card => 8.0,
            Self::Activity => 6.0,
            // A circle.
            Self::VoiceRow => 9.0,
        }
    }

    /// The controller glyph's side on the glyph tile.
    #[must_use]
    pub const fn glyph(self) -> f32 {
        match self {
            Self::Card => 34.0,
            Self::Activity => 26.0,
            // The DM and friends rows' controller (`status_popout::GAME_ICON`).
            Self::VoiceRow => 16.0,
        }
    }

    /// Whether the icon is drawn before the cover: at [`GameIconSize::VoiceRow`], where the
    /// 32 px Steam icon is sharper than the 128 px cover cut down; the larger tiles draw the
    /// cover first.
    #[must_use]
    pub const fn icon_first(self) -> bool {
        matches!(self, Self::VoiceRow)
    }

    /// Whether the glyph is drawn bare, without the tile under it (at
    /// [`GameIconSize::VoiceRow`]).
    #[must_use]
    pub const fn bare_glyph(self) -> bool {
        matches!(self, Self::VoiceRow)
    }

    /// The `size` the cover picture is asked for: [`COVER_REQUEST`] at every size.
    #[must_use]
    pub const fn cover_request(self) -> u32 {
        COVER_REQUEST
    }
}

/// What a tile can show: the pictures of a game on the account's media host (the cover when
/// the activity has one, and the icon), or the glyph alone. Its `Debug` names no URL, so no
/// hash reaches a log.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum GameIconSlot {
    /// The stored pictures: the cover at [`GameIconSize::cover_request`]
    /// (`media_urls::game_cover`), when the activity has one, and the icon at
    /// [`ICON_REQUEST`] (`media_urls::game_icon`).
    Image { cover: Option<Url>, icon: Url },
    /// The controller glyph: a game added by hand, a Steam game without an icon, or no
    /// media host to load from.
    Glyph,
}

impl std::fmt::Debug for GameIconSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Image { cover: Some(_), .. } => "Image(cover)",
            Self::Image { cover: None, .. } => "Image",
            Self::Glyph => "Glyph",
        })
    }
}

impl GameIconSlot {
    /// The cover picture's URL, when the activity has one.
    #[must_use]
    pub fn cover(&self) -> Option<&Url> {
        match self {
            Self::Image { cover, .. } => cover.as_ref(),
            Self::Glyph => None,
        }
    }

    /// The icon's URL.
    #[must_use]
    pub fn icon(&self) -> Option<&Url> {
        match self {
            Self::Image { icon, .. } => Some(icon),
            Self::Glyph => None,
        }
    }

    /// The URLs to ask for now, given where each stands (`state`, `Images::state`): the
    /// cover when there is one, and the icon only when there is no cover or the cover failed
    /// or was refused. Nothing for the glyph.
    #[must_use]
    pub fn wanted(&self, state: impl Fn(&Url) -> ImageState) -> Vec<&Url> {
        self.wanted_kinds(state)
            .into_iter()
            .map(|(url, _)| url)
            .collect()
    }

    /// [`GameIconSlot::wanted`], each URL with the kind it is loaded as: the cover as
    /// [`RestrictedKind::GameCover`] (a `404` is final), the icon as
    /// [`RestrictedKind::GameIcon`].
    #[must_use]
    pub fn wanted_kinds(&self, state: impl Fn(&Url) -> ImageState) -> Vec<(&Url, RestrictedKind)> {
        match self {
            Self::Glyph => Vec::new(),
            Self::Image { cover: None, icon } => vec![(icon, RestrictedKind::GameIcon)],
            Self::Image {
                cover: Some(cover),
                icon,
            } => {
                let cover = (cover, RestrictedKind::GameCover);
                if cover_failed(state(cover.0)) {
                    vec![cover, (icon, RestrictedKind::GameIcon)]
                } else {
                    vec![cover]
                }
            }
        }
    }

    /// [`GameIconSlot::wanted_kinds`] for a tile drawn at `size`: at a size that draws the
    /// icon first ([`GameIconSize::icon_first`]), the icon, and the cover too (when there is
    /// one) only once the icon failed or was refused; else the cover first, as there.
    #[must_use]
    pub fn wanted_kinds_at(
        &self,
        size: GameIconSize,
        state: impl Fn(&Url) -> ImageState,
    ) -> Vec<(&Url, RestrictedKind)> {
        if !size.icon_first() {
            return self.wanted_kinds(state);
        }
        match self {
            Self::Glyph => Vec::new(),
            Self::Image { cover, icon } => {
                let mut wanted = vec![(icon, RestrictedKind::GameIcon)];
                if let Some(cover) = cover
                    && cover_failed(state(icon))
                {
                    wanted.push((cover, RestrictedKind::GameCover));
                }
                wanted
            }
        }
    }

    /// The URL whose picture the tile draws now, given where each stands (`state`); `None`
    /// for the glyph tile. The cover once it has loaded; while it loads (or waits for its
    /// retry) the icon if that is already there, else the glyph; without a cover, the icon
    /// once loaded.
    #[must_use]
    pub fn shown(&self, state: impl Fn(&Url) -> ImageState) -> Option<&Url> {
        let Self::Image { cover, icon } = self else {
            return None;
        };
        if let Some(cover) = cover
            && state(cover) == ImageState::Ready
        {
            return Some(cover);
        }
        (state(icon) == ImageState::Ready).then_some(icon)
    }

    /// [`GameIconSlot::shown`] for a tile drawn at `size`: at a size that draws the icon
    /// first ([`GameIconSize::icon_first`]), the icon once loaded, else the cover once
    /// loaded, else the glyph; else as there.
    #[must_use]
    pub fn shown_at(&self, size: GameIconSize, state: impl Fn(&Url) -> ImageState) -> Option<&Url> {
        if !size.icon_first() {
            return self.shown(state);
        }
        let Self::Image { cover, icon } = self else {
            return None;
        };
        std::iter::once(icon)
            .chain(cover)
            .find(|url| state(url) == ImageState::Ready)
    }

    /// The loaded picture the tile draws now, from `images` ([`GameIconSlot::shown`]).
    #[must_use]
    pub fn picture<'i>(&self, images: &'i crate::images::Images) -> Option<&'i Handle> {
        self.shown(|url| images.state(url))
            .and_then(|url| images.get(url))
    }

    /// The loaded picture a tile at `size` draws now ([`GameIconSlot::shown_at`]).
    #[must_use]
    pub fn picture_at<'i>(
        &self,
        size: GameIconSize,
        images: &'i crate::images::Images,
    ) -> Option<&'i Handle> {
        self.shown_at(size, |url| images.state(url))
            .and_then(|url| images.get(url))
    }
}

/// Whether a cover that stands at `state` will not be shown for now: failed (and waiting for
/// its retry) or refused for good.
fn cover_failed(state: ImageState) -> bool {
    matches!(state, ImageState::Failed { .. } | ImageState::TooLarge)
}

/// The slot of a game whose activity carries `icon`, drawn at `size` on `app`'s server:
/// `None` while the server has no game icons (`Session::game_icons`), so that the row or
/// card is drawn exactly as without the feature; else the pictures' URLs (the cover at
/// [`GameIconSize::cover_request`] when the activity has one, the icon at
/// [`ICON_REQUEST`]), or [`GameIconSlot::Glyph`] without an icon or a media host.
#[must_use]
pub fn slot(app: &App, icon: Option<&GameIcon>, size: GameIconSize) -> Option<GameIconSlot> {
    if !app.session.game_icons {
        return None;
    }
    let image = icon.and_then(|icon| match &app.session.auth {
        flaxative_core::Auth::LoggedIn { endpoints, .. } => {
            let picture = flaxative_core::media_urls::game_icon(endpoints, icon, ICON_REQUEST)?;
            Some(GameIconSlot::Image {
                cover: flaxative_core::media_urls::game_cover(
                    endpoints,
                    icon,
                    size.cover_request(),
                ),
                icon: picture,
            })
        }
        _ => None,
    });
    Some(image.unwrap_or(GameIconSlot::Glyph))
}

/// The tile of `slot` at `size`: `image` (the loaded picture [`GameIconSlot::picture`]
/// chose) when there is one, else the glyph tile.
pub fn tile<'a, M: 'a>(
    slot: &GameIconSlot,
    image: Option<&Handle>,
    size: GameIconSize,
) -> Element<'a, M> {
    tile_faded(slot, image, size, 1.0)
}

/// [`tile`] at `opacity` (a row drawn faded draws its tile faded with it).
pub fn tile_faded<'a, M: 'a>(
    slot: &GameIconSlot,
    picture: Option<&Handle>,
    size: GameIconSize,
    opacity: f32,
) -> Element<'a, M> {
    let edge = size.edge();
    let radius = size.radius();
    let picture = match slot {
        GameIconSlot::Image { .. } => picture.cloned(),
        GameIconSlot::Glyph => None,
    };
    if picture.is_none() && size.bare_glyph() {
        // The controller alone, in the row's muted colour, centred in the tile's square.
        return container(
            svg(icons::svg(IconName::GameController))
                .width(Length::Fixed(size.glyph()))
                .height(Length::Fixed(size.glyph()))
                .style(move |theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_primary_muted.scale_alpha(opacity)),
                }),
        )
        .center(Length::Fixed(edge))
        .into();
    }
    // The rounded square under everything: the glyph tile's fill, and what a picture with
    // transparent pixels is seen on. The glyph tile has a 1 px edge in the dark themes, where
    // its fill is close to the list's and the card's backgrounds (whole-branch review).
    let glyph = picture.is_none();
    let ground = container(Space::new())
        .width(Length::Fixed(edge))
        .height(Length::Fixed(edge))
        .style(move |theme: &Theme| container::Style {
            background: Some(
                theme
                    .colors()
                    .background_tertiary
                    .scale_alpha(opacity)
                    .into(),
            ),
            border: if glyph && !crate::theme::palette::is_light(theme) {
                border::rounded(radius).width(1.0).color(
                    theme
                        .colors()
                        .border_color_hover
                        .scale_alpha(GLYPH_EDGE_ALPHA * opacity),
                )
            } else {
                border::rounded(radius)
            },
            ..container::Style::default()
        });
    let stack = Stack::new()
        .width(Length::Fixed(edge))
        .height(Length::Fixed(edge))
        .push(ground);
    match picture {
        Some(handle) => stack
            .push(
                image(handle)
                    .width(Length::Fixed(edge))
                    .height(Length::Fixed(edge))
                    .content_fit(ContentFit::Cover)
                    .filter_method(FilterMethod::Linear)
                    .opacity(opacity)
                    .border_radius(crate::theme::view_corner(radius)),
            )
            // The 1 px inner border, inside the picture's rounded edge.
            .push(
                container(Space::new())
                    .width(Length::Fixed(edge))
                    .height(Length::Fixed(edge))
                    .style(move |theme: &Theme| container::Style {
                        border: border::rounded(radius).width(1.0).color(
                            theme
                                .colors()
                                .border_color
                                .scale_alpha(BORDER_ALPHA * opacity),
                        ),
                        ..container::Style::default()
                    }),
            )
            .into(),
        None => stack
            .push(
                container(
                    svg(icons::svg(IconName::GameController))
                        .width(Length::Fixed(size.glyph()))
                        .height(Length::Fixed(size.glyph()))
                        .style(move |theme: &Theme, _| svg::Style {
                            color: Some(theme.colors().text_tertiary.scale_alpha(opacity)),
                        }),
                )
                .center(Length::Fixed(edge)),
            )
            .into(),
    }
}
