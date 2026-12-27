//! The user profile popout: the card the web app's `UserProfilePopout` shows when a user is
//! clicked (`fork:fluxer_app/src/features/user/components/popouts/UserProfilePopout.tsx`,
//! `profile/profile_card/*`). The model is `flaxative_core::selectors::profile::popout`; this
//! module draws it and says what its button does. Where it opens and how it closes is
//! [`crate::widgets::popout`].
//!
//! ```text
//! +-----------------------------+  305 px: 300 + the 2.5 px accent border on each side
//! | banner (accent / image) 105 |
//! |  (avatar 80)                |  header 140, avatar at 10,55 in a 3.2 px ring
//! | name, tag, pronouns         |  content: 16 px sides, 8 px gaps
//! | bio (3 lines)               |
//! | Member since                |
//! | Roles                       |
//! | [ Message ]                 |  footer: 16 px above, 12 px sides
//! +-----------------------------+
//! ```
//!
//! Daily use 38 (spec §3.10, #217) adds, in the original's order
//! (`UserProfilePopout.tsx:261-420`, [`sections`]): the badges over the banner's lower right,
//! the custom status, the voice activity card, "View full profile" under a bio longer than
//! its three lines, the local time and the compact connections; a click on the avatar or the
//! name opens the full profile ([`super::profile_modal`]). The display name shrinks with its
//! length ([`name_size`], #218). The bio draws its lists and reveals a spoiler on a click
//! (#218); with MANAGE_ROLES the roles are added and removed here (#217). Left out: the hover
//! icons (note, the community profile), the voice card's participants, preview and join
//! button, whole-card opacity and the skeleton's shimmer.

use flaxative_core::App;
use flaxative_core::selectors::profile::{
    LOCAL_TIME_TITLE, LocalTime, MemberSince, PRODUCT_NAME, ProfileAction, ProfileBadgeView,
    ProfileConnection, ProfileLoad, ProfilePopout, ProfileRole, VoiceActivity,
};
use flaxative_core::theme_css::Part;
use fluxer_proto::{Snowflake, UserStatus};
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, Space, column, container, image, mouse_area, row, space, stack, svg, text,
};
use iced::{
    Border, Center, Color, ContentFit, Fill, Length, Padding, Pixels, Rectangle, Size, border,
};

use super::media::{self, Animate};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::theme::skin::{inside, keep_corners, surface, view_border};
use crate::widgets::game_icon::{self, GameIconSize, GameIconSlot};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::inline_flow::measure_text;
use crate::widgets::panel::{boxed, framed};
use crate::widgets::round_image::picture_corners;
use crate::widgets::tag_chip::{self, ChipSize};
use crate::widgets::{avatar, popout, rich_text, tooltip};

/// `--profile-card-width`: the 300 px content and the border (`UserProfilePopout.module.css:44-55`).
pub const WIDTH: f32 = 305.0;
/// `PROFILE_CARD_BORDER_WIDTH` (`UserProfileSurfaceGeometry.ts`).
const BORDER: f32 = 2.5;
/// `.profileCard { border-radius: 0.375rem }` (`ProfileCardLayout.module.css:11-22`).
const RADIUS: f32 = 6.0;
/// `.profileCard { gap: 0.25rem; padding-bottom: 0.75rem }`.
const CARD_GAP: f32 = 4.0;
const CARD_BOTTOM: f32 = 12.0;
/// `.header { height: 8.75rem }`, `.bannerWrapper { min-height: 105px }`
/// (`ProfileCardBanner.module.css:3-15`).
const HEADER_HEIGHT: f32 = 140.0;
const BANNER_HEIGHT: f32 = 105.0;
/// `.avatarButton { top: 3.4375rem; inset-inline-start: 0.625rem; border: 0.2rem }`, 80 px.
const AVATAR_TOP: f32 = 55.0;
const AVATAR_LEFT: f32 = 10.0;
const AVATAR_RING: f32 = 3.2;
const AVATAR: f32 = 80.0;
/// The avatar's ring ends 1.4 px below the header (55 + 86.4 > 140); the header is laid out
/// that much taller and the content's top padding that much smaller, so nothing clips.
const AVATAR_OVERHANG: f32 = AVATAR_TOP + AVATAR + 2.0 * AVATAR_RING - HEADER_HEIGHT;
/// `.content { gap: 0.5rem; padding-top: 0.5rem; padding-inline: 1rem }`
/// (`ProfileCardContent.module.css:3-10`).
const CONTENT_GAP: f32 = 8.0;
const CONTENT_PADDING: Padding = Padding {
    top: 8.0 - AVATAR_OVERHANG,
    right: 16.0,
    bottom: 0.0,
    left: 16.0,
};
/// The display name's largest size: 1.25rem, 500, line-height 1.5rem
/// (`ProfileCardUserInfo.module.css:15-31`); [`name_size`] shrinks a long one.
const NAME_SIZE: f32 = 20.0;
/// `.profileDisplayName`'s smallest size, 1.0625rem.
const NAME_MIN_SIZE: f32 = 17.0;

/// The display name's size in the popout (`.profileDisplayName { font-size:
/// clamp(1.0625rem, calc(30rem / var(--profile-display-name-length)), 1.25rem) }`,
/// `UserProfilePopout.module.css:47-49`; the length in characters, at least 1, #218): 20 px
/// up to 24 characters, then smaller, 17 px from 29 on.
#[must_use]
pub fn name_size(name: &str) -> f32 {
    let length = name.chars().count().max(1);
    #[expect(clippy::cast_precision_loss, reason = "a name's length")]
    let fitted = 480.0 / length as f32;
    fitted.clamp(NAME_MIN_SIZE, NAME_SIZE)
}
const NAME_LINE_HEIGHT: f32 = 24.0;
/// `.username { font-size: 0.875rem; line-height: 1.125rem; color: --text-tertiary }`.
const TAG_SIZE: f32 = 14.0;
const TAG_LINE_HEIGHT: f32 = 18.0;
/// `.pronouns { font-size: 0.8125rem; margin-top: 0.25rem }`.
const PRONOUNS_SIZE: f32 = 13.0;
/// `.markup.bio { font-size: 0.875rem; line-height: 1.5 }` clamped to 3 lines
/// (`Markup.module.css:22-25`, `UserProfileShared.module.css:11-20`).
const BIO_SIZE: f32 = 14.0;
const BIO_LINE_HEIGHT: f32 = 21.0;
const BIO_LINES: f32 = 3.0;
/// `.membershipTitle`, `.rolesTitle`: 600, 0.875rem (`UserProfileShared.module.css:36-70`).
const SECTION_SIZE: f32 = 14.0;
const SECTION_GAP: f32 = 4.0;
/// `.membershipIcon`: 16 px.
const DATE_ICON: f32 = 16.0;
/// Role pills (`RoleManagement.module.css:3-70`): 1.5rem high, 0.25rem radius, padding and
/// gaps, 0.75rem 600 text, a 0.75rem dot, names up to 12.5rem.
const PILL_HEIGHT: f32 = 24.0;
const PILL_RADIUS: f32 = 4.0;
const PILL_PADDING: f32 = 4.0;
const PILL_GAP: f32 = 4.0;
const PILL_TEXT: f32 = 12.0;
const PILL_DOT: f32 = 12.0;
const PILL_NAME_MAX: f32 = 200.0;
/// `int2rgb(0)`: a role without a colour (`ColorUtils.ts:42-45`).
const NO_ROLE_COLOR: Color = palette::NO_ROLE_COLOR;
/// `.footerSection { padding-top: 1rem; padding-inline: 0.75rem }`.
const FOOTER_PADDING: Padding = Padding {
    top: 16.0,
    right: 12.0,
    bottom: 0.0,
    left: 12.0,
};
/// `.button.small { height: 2.125rem; padding: 0.375rem 0.625rem }` (`Button.module.css:44-49`).
const BUTTON_HEIGHT: f32 = 34.0;
/// `.containerPopout { top: 9.0625rem; inset-inline-end: 0.625rem; padding: 0.25rem;
/// gap: 0.375rem }`, `.badgeDesktop { 1.5rem }` (`UserProfileBadges.module.css`).
const BADGES_BOTTOM: f32 = 145.0;
const BADGES_END: f32 = 10.0;
const BADGES_PADDING: f32 = 4.0;
const BADGES_GAP: f32 = 6.0;
const BADGE_SIZE: f32 = 24.0;
/// `PROFILE_SKELETON_HEIGHT` (`UserProfileSurfaceGeometry.ts`).
const SKELETON_HEIGHT: f32 = 520.0;
/// `.alert` (`WarningAlert.module.css`): a 0.25rem bar, 0.375rem × (1rem, 0.75rem) padding,
/// 0.8125rem text at 1.4.
const ALERT_BAR: f32 = 4.0;
const ALERT_TEXT: f32 = 13.0;

/// What the user did in the popout.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A click outside it.
    Close,
    /// "Message".
    Message(Snowflake),
    /// "Edit profile".
    EditProfile,
    /// A link in the bio.
    Link(String),
    /// Spoiler `index` of the bio was clicked: revealed, or hidden again (#218; the main
    /// screen keeps which, `profile_modal::State::bio_revealed`).
    Spoiler(usize),
    /// Nothing to do (a bio's mention or selection, which a bio does not have).
    Nothing,
    /// The pointer entered (`true`) or left the banner: it plays meanwhile when GIFs do not
    /// play on their own.
    BannerHovered(bool),
    /// "View full profile", or a click on the avatar or the name (Daily use 38).
    ViewFullProfile,
    /// The voice activity card's community or channel: go there.
    Voice {
        guild_id: Option<Snowflake>,
        channel_id: Snowflake,
    },
    /// The community tag chip beside the name (#1530): its tag card, beside `bounds`.
    OpenTagCard {
        guild_id: Snowflake,
        bounds: Rectangle,
    },
    /// The roles section's "Add role" button (`AddRoleButton`, #217): the menu of the
    /// community's roles, under `bounds`.
    AddRole {
        guild_id: Snowflake,
        user_id: Snowflake,
        bounds: Rectangle,
    },
    /// A pill's "Remove role {name}" (`RoleBadge`, #217).
    RemoveRole {
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
    },
}

/// A section of the popout's content, in the original's order (`UserProfilePopout.tsx:289-375`);
/// only those with something to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// The load failure or the limited-profile notice.
    Notices,
    /// Display name, tag and pronouns.
    Names,
    CustomStatus,
    /// The "Playing" card (Game activity spec §9.1): before the voice card. There is no
    /// original; [`sections_in`] adds it.
    Activity,
    VoiceActivity,
    /// The bio, with "View full profile" when it is cut.
    Bio,
    LocalTime,
    MemberSince,
    Roles,
    /// The compact connections, under a line.
    Connections,
}

/// The sections `model` shows, in order.
#[must_use]
pub fn sections(model: &ProfilePopout) -> Vec<Section> {
    let shown = [
        (Section::Notices, !model.notices.is_empty()),
        (Section::Names, true),
        (Section::CustomStatus, model.custom_status.is_some()),
        (Section::VoiceActivity, !model.voice_activity.is_empty()),
        (Section::Bio, model.bio.is_some()),
        (Section::LocalTime, model.local_time.is_some()),
        (Section::MemberSince, true),
        // Also without roles for whoever may manage them (#217).
        (
            Section::Roles,
            !model.roles.is_empty() || model.can_manage_roles || model.can_self_assign_roles,
        ),
        (Section::Connections, !model.connections.is_empty()),
    ];
    shown
        .into_iter()
        .filter_map(|(section, show)| show.then_some(section))
        .collect()
}

/// [`sections`] with the "Playing" card before the voice card while the user plays a game
/// others see (Game activity spec §9.1), and without the connections while streaming privacy
/// masks personal information; otherwise exactly [`sections`].
#[must_use]
pub fn sections_in(model: &ProfilePopout, app: &App) -> Vec<Section> {
    let mut shown = sections(model);
    // `UserProfileConnections` draws nothing while streaming privacy hides personal
    // information (`UserProfileShared.tsx:515-517`; #1244).
    if flaxative_core::settings::streamer::masks(app).personal_information {
        shown.retain(|section| *section != Section::Connections);
    }
    if super::status_popout::activity(app, model.user_id).is_some() {
        let at = shown
            .iter()
            .position(|section| {
                !matches!(
                    section,
                    Section::Notices | Section::Names | Section::CustomStatus
                )
            })
            .unwrap_or(shown.len());
        shown.insert(at, Section::Activity);
    }
    shown
}

/// The "Playing" card (Game activity spec §9.1): the title, the game's name and, when the
/// user shares a start time, the time played (`0:42`, `25:07`, `1:25:07`) at the store's
/// clock, which the shell advances once a second while the card is on screen. On a server
/// with game icons (game icons spec §7.3, client plan Task 7) it also has the game's icon
/// tile. Its `Debug` names no game and no icon.
#[derive(Clone, PartialEq, Eq)]
pub struct ActivityCard {
    pub title: &'static str,
    pub name: String,
    pub time: Option<String>,
    /// The 64 px tile left of the name and the time (#1523): the cover's URL at
    /// `CARD_COVER_REQUEST` and the icon's, or the glyph; `None` while the server has no game
    /// icons, and the card is then drawn as without the feature.
    pub icon: Option<GameIconSlot>,
}

impl std::fmt::Debug for ActivityCard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActivityCard")
            .field("time", &self.time)
            .field("icon", &self.icon)
            .finish_non_exhaustive()
    }
}

/// The "Playing" card of `user_id`; `None` while they play nothing others see.
#[must_use]
pub fn activity_card(app: &App, user_id: Snowflake) -> Option<ActivityCard> {
    let activity = super::status_popout::activity(app, user_id)?;
    let now = app.notif_settings.now();
    Some(ActivityCard {
        title: super::status_popout::PLAYING,
        icon: game_icon::slot(app, activity.icon.as_ref(), GameIconSize::Card),
        name: activity.name,
        time: activity
            .started_at
            .map(|started| flaxative_core::presence::elapsed_label(started, now)),
    })
}

/// The line of the "Playing" card with a game tile (game icons spec §7.3, §11 D2; #1523):
/// the 64 px tile, then a column of the name and the time on two 16 px lines, centred on the
/// tile; the name alone is centred on it.
pub const CARD_ICON_GAP: f32 = 12.0;
const CARD_LINE_HEIGHT: f32 = 16.0;

/// The "Playing" card in the voice card's style (`voice_card`): the title over the controller
/// icon, the name and the time. With a game icon slot (a server with game icons), the title
/// over the 64 px tile (the cover, else the icon enlarged, as loaded in `media`, else the
/// glyph) beside the name and under it the time.
pub fn activity_card_view<'a>(card: &ActivityCard, media: &media::State) -> Element<'a, Message> {
    let title = text(card.title.to_uppercase())
        .size(12.0)
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let icon = svg(icons::svg(IconName::GameController))
        .width(16.0)
        .height(16.0)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let name = text(card.name.clone())
        .size(13.0)
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let time = card.time.clone().map(|time| {
        text(time)
            .size(13.0)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            })
    });
    let line: Element<'a, Message> = match &card.icon {
        None => row![icon, container(name).width(Fill).clip(true)]
            .push(time)
            .spacing(6)
            .align_y(Center)
            .into(),
        Some(slot) => {
            let picture = slot.picture(&media.images);
            let tile = game_icon::tile(slot, picture, GameIconSize::Card);
            let lines = Column::new()
                .push(name.line_height(Pixels(CARD_LINE_HEIGHT)))
                .push(time.map(|time| time.line_height(Pixels(CARD_LINE_HEIGHT))));
            row![tile, container(lines).width(Fill).clip(true)]
                .spacing(CARD_ICON_GAP)
                .align_y(Center)
                .height(GameIconSize::Card.edge())
                .into()
        }
    };
    container(column![title, line].spacing(4))
        .width(Fill)
        .padding([12.0, 14.0])
        .style(voice_card_style)
        .into()
}

/// `base` with the popout of `model` open over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &ProfilePopout,
    app: &'a App,
    media: &media::State,
    revealed: &std::collections::BTreeSet<usize>,
    wrap: impl Fn(Message) -> M + 'a,
    switch: impl Fn(Snowflake, Rectangle) -> M + 'a,
) -> Element<'a, M> {
    let anchor = Rectangle {
        x: model.anchor.x,
        y: model.anchor.y,
        width: model.anchor.width,
        height: model.anchor.height,
    };
    let close = wrap(Message::Close);
    let card = card_with(model, app, media, &Pictures::default(), revealed);
    popout::profile(
        base,
        card.map(wrap),
        anchor,
        close,
        switch,
        (!media::reduced_motion(app)).then_some(model.user_id),
    )
}

/// Pictures drawn in place of the model's avatar and banner: Settings → Profile's preview
/// shows a picked or cropped file, which only the page has (Profile plan, Task 9; spec §7
/// "Preview").
#[derive(Clone, Debug, Default)]
pub struct Pictures {
    pub avatar: Option<image::Handle>,
    pub banner: Option<image::Handle>,
}

/// The card.
pub fn card<'a>(model: &ProfilePopout, app: &'a App, media: &media::State) -> Element<'a, Message> {
    card_with(
        model,
        app,
        media,
        &Pictures::default(),
        &std::collections::BTreeSet::new(),
    )
}

/// The card with `pictures` over the model's avatar and banner, and the bio's `revealed`
/// spoilers shown.
pub fn card_with<'a>(
    model: &ProfilePopout,
    app: &'a App,
    media: &media::State,
    pictures: &Pictures,
    revealed: &std::collections::BTreeSet<usize>,
) -> Element<'a, Message> {
    let accent = rgb(model.accent);
    // A REST cache miss need not hide gateway data. Use the same scoped sections
    // (including streamer masks) as the warm card, leaving unknown users on the skeleton.
    let loading = model.load == ProfileLoad::Loading;
    let known = app.users.get(model.user_id).is_some()
        || matches!(&model.member_since, MemberSince::Guild { .. });
    let body: Element<'a, Message> = if loading && !known {
        skeleton(
            header(model, app, media, pictures, accent),
            names(model, None),
        )
    } else {
        column![
            header(model, app, media, pictures, accent),
            content(model, app, media, revealed)
        ]
        .push(if loading {
            Some(
                container(date_text("Loading profile…"))
                    .padding(FOOTER_PADDING)
                    .into(),
            )
        } else {
            footer(model)
        })
        .spacing(CARD_GAP)
        .into()
    };
    let line = frame().width;
    container(body)
        .width(WIDTH)
        .padding(Padding {
            top: line,
            right: line,
            bottom: line + CARD_BOTTOM,
            left: line,
        })
        .style(surface(Part::ProfileCard, move |theme: &Theme| {
            container::Style {
                background: Some(theme.colors().background_primary.into()),
                border: border::rounded(RADIUS).width(BORDER).color(accent),
                ..container::Style::default()
            }
        }))
        .on_glass(Part::ProfileCard, RADIUS)
}

/// The line around the card, but for its colour.
fn frame() -> Border {
    view_border(Part::ProfileCard, border::rounded(RADIUS).width(BORDER))
}

/// The banner of a profile, `size` large, at the top of a card with the line `frame`:
/// `picture` over the accent colour. The picture takes the corners a theme gives the card.
pub(super) fn banner<'a, M: 'a>(
    picture: Option<image::Handle>,
    accent: Color,
    frame: Border,
    size: Size,
) -> Element<'a, M> {
    // `border-radius: calc(radius - border) calc(radius - border) 0 0`.
    let corners = inside(frame).bottom(0.0);
    let themed = crate::theme::view_theme().skin().is_some();
    let picture = picture.map(|handle| {
        let crop = themed
            .then(|| centre_crop(&handle, size.width / size.height))
            .flatten();
        let picture = image(handle)
            .content_fit(ContentFit::Cover)
            .width(Fill)
            .height(Fill);
        match crop {
            Some(region) => picture.crop(region).border_radius(picture_corners(corners)),
            None => picture,
        }
    });
    container(picture)
        .width(Fill)
        .height(size.height)
        .clip(true)
        .style(move |_: &Theme| {
            keep_corners();
            container::Style {
                background: Some(accent.into()),
                border: border::rounded(corners),
                ..container::Style::default()
            }
        })
        .into()
}

/// The part of the picture of `handle` that a box of `aspect` covered by it shows. `None` when
/// the size of the picture is not known.
fn centre_crop(handle: &image::Handle, aspect: f32) -> Option<Rectangle<u32>> {
    let mut region = super::sidebar::top_centre_crop(handle, aspect)?;
    let image::Handle::Rgba { height, .. } = handle else {
        return None;
    };
    region.y = height.saturating_sub(region.height) / 2;
    Some(region)
}

/// The banner with the avatar over its lower edge.
fn header<'a>(
    model: &ProfilePopout,
    app: &App,
    media: &media::State,
    pictures: &Pictures,
    accent: Color,
) -> Element<'a, Message> {
    let picture = pictures.banner.clone().or_else(|| {
        model
            .banner
            .as_ref()
            .and_then(|banner| media.image(banner, media::profile_banner_animates(app, media)))
    });
    let frame = frame();
    let size = Size::new(WIDTH - 2.0 * frame.width, BANNER_HEIGHT);
    let banner = mouse_area(banner(picture, accent, frame, size))
        .on_enter(Message::BannerHovered(true))
        .on_exit(Message::BannerHovered(false))
        .interaction(iced::mouse::Interaction::Idle);

    let source = pictures.avatar.clone().map_or_else(
        || media.avatar(&model.avatar, Animate::Playing),
        avatar::Source::Image,
    );
    let presence = (!matches!(model.status, UserStatus::Offline | UserStatus::Invisible))
        .then(|| model.status.clone());
    let ring = container(avatar::view_part(
        Part::ProfileCardAvatarImage,
        source,
        AVATAR,
        presence,
        crate::theme::view_color(|colors| colors.background_primary),
        1.0,
    ))
    .padding(AVATAR_RING)
    .style(surface(Part::ProfileCardAvatar, |theme: &Theme| {
        let corner = avatar::corner_of(theme, Part::ProfileCardAvatarImage, AVATAR);
        container::Style {
            background: Some(theme.colors().background_primary.into()),
            border: border::rounded(corner + AVATAR_RING),
            ..container::Style::default()
        }
    }));
    let ring = mouse_area(ring)
        .on_press(Message::ViewFullProfile)
        .interaction(iced::mouse::Interaction::Pointer);
    let avatar_layer = column![
        space().height(AVATAR_TOP),
        row![space().width(AVATAR_LEFT), ring]
    ];
    // `.containerPopout`: its bottom 9.0625rem from the card's top, 0.625rem from its end.
    let badges_layer = (!model.badges.is_empty()).then(|| {
        column![
            space().height(BADGES_BOTTOM - BADGE_SIZE - 2.0 * BADGES_PADDING),
            row![
                space().width(Fill),
                badges_box(&model.badges, media),
                space().width(BADGES_END)
            ]
        ]
    });
    // A stack takes the size of its first layer: the header's whole height.
    stack![
        column![
            banner,
            space().height(HEADER_HEIGHT + AVATAR_OVERHANG - BANNER_HEIGHT)
        ]
        .width(Fill),
        avatar_layer
    ]
    .push(badges_layer)
    .width(Fill)
    .height(HEADER_HEIGHT + AVATAR_OVERHANG)
    .into()
}

/// `.containerPopout`: the badges on `--background-secondary` at 80 %.
fn badges_box<'a>(badges: &[ProfileBadgeView], media: &media::State) -> Element<'a, Message> {
    container(badge_row(badges, media))
        .padding(BADGES_PADDING)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.scale_alpha(0.8).into()),
            border: border::rounded(6.0),
            ..container::Style::default()
        })
        .into()
}

/// The badges in a row, 0.375rem apart (the full profile draws them beside the tag).
pub(crate) fn badge_row<'a>(
    badges: &[ProfileBadgeView],
    media: &media::State,
) -> Element<'a, Message> {
    iced::widget::Row::with_children(badges.iter().map(|badge| badge_view(badge, media)))
        .spacing(BADGES_GAP)
        .align_y(Center)
        .into()
}

/// One badge, 1.5rem high: its image (or its caption), its label as the tooltip; a badge
/// with `href` opens it (through the external-link rules).
fn badge_view<'a>(badge: &ProfileBadgeView, media: &media::State) -> Element<'a, Message> {
    let width = BADGE_SIZE
        * badge
            .aspect_ratio
            .map_or(1.0, |ratio| ratio.clamp(0.25, 8.0) as f32);
    let picture = badge
        .image
        .as_deref()
        .and_then(|url| url::Url::parse(url).ok())
        .and_then(|still| {
            media.image(
                &flaxative_core::media_urls::MediaImage {
                    still,
                    animated: None,
                },
                Animate::No,
            )
        });
    let content: Element<'a, Message> = match (picture, &badge.caption) {
        (Some(handle), _) => image(handle)
            .width(width)
            .height(BADGE_SIZE)
            .content_fit(ContentFit::Contain)
            .into(),
        (None, Some(caption)) => text(caption.clone())
            .size(20.0)
            .line_height(Pixels(BADGE_SIZE))
            .font(iced::Font {
                weight: iced::font::Weight::Bold,
                ..crate::theme::fonts::FONT_SANS
            })
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(crate::theme::palette::brand_accent(theme)),
            })
            .into(),
        (None, None) => Space::new().width(width).height(BADGE_SIZE).into(),
    };
    let content: Element<'a, Message> = match &badge.href {
        Some(href) => mouse_area(content)
            .on_press(Message::Link(href.clone()))
            .interaction(iced::mouse::Interaction::Pointer)
            .into(),
        None => content,
    };
    tooltip::tooltip_for(content, &badge.label, iced::widget::tooltip::Position::Top).into()
}

fn content<'a>(
    model: &ProfilePopout,
    app: &'a App,
    media: &media::State,
    revealed: &std::collections::BTreeSet<usize>,
) -> Element<'a, Message> {
    let sections: Vec<Element<'a, Message>> = sections_in(model, app)
        .into_iter()
        .map(|section| match section {
            Section::Notices => Column::with_children(model.notices.iter().map(|n| alert(n)))
                .spacing(CONTENT_GAP)
                .into(),
            Section::Names => names(
                model,
                profile_chip(app, model.user_id, model.guild_id, media),
            ),
            Section::CustomStatus => custom_status(model, app, media),
            Section::Activity => activity_card(app, model.user_id).map_or_else(
                || Space::new().into(),
                |card| activity_card_view(&card, media),
            ),
            Section::VoiceActivity => voice_activity(
                &model.voice_activity,
                flaxative_core::selectors::is_streaming(app, model.user_id),
            ),
            Section::Bio => bio_section(
                model.bio.as_deref().unwrap_or_default(),
                app,
                media,
                revealed,
            ),
            Section::LocalTime => model
                .local_time
                .as_ref()
                .map_or_else(|| Space::new().into(), local_time),
            Section::MemberSince => member_since(&model.member_since, media),
            Section::Roles => roles(
                &model.roles,
                managed_by_viewer(model),
                self_assignable_by_viewer(model),
            ),
            Section::Connections => connections_compact(&model.connections),
        })
        .collect();
    container(Column::with_children(sections).spacing(CONTENT_GAP))
        .padding(CONTENT_PADDING)
        .width(Fill)
        .into()
}

/// The custom status under the name (`.profileCustomStatusText`: 0.75rem, 1rem,
/// `--text-primary-muted`).
fn custom_status<'a>(
    model: &ProfilePopout,
    app: &'a App,
    media: &media::State,
) -> Element<'a, Message> {
    let Some(status) = &model.custom_status else {
        return Space::new().into();
    };
    let line = super::status_popout::line_view_sized(
        status,
        super::status_popout::images(media, super::status_popout::endpoints(app)),
        12.0,
        16.0,
        crate::theme::fonts::FONT_SANS,
        |theme: &Theme| theme.colors().text_primary_muted,
    );
    framed(Part::ProfileCardStatus, line)
}

/// The bio cut to three lines, and "View full profile" under it when it is cut
/// (`UserProfileBio` with `onShowMore`).
fn bio_section<'a>(
    bio: &str,
    app: &'a App,
    media: &media::State,
    revealed: &std::collections::BTreeSet<usize>,
) -> Element<'a, Message> {
    let mut section =
        column![bio_view(bio, app, Some(media), Some(BIO_LINES), revealed)].spacing(8);
    if bio_overflows(
        bio,
        WIDTH - 2.0 * frame().width - CONTENT_PADDING.left - CONTENT_PADDING.right,
    ) {
        section = section.push(
            mouse_area(
                text("View full profile")
                    .size(12.0)
                    .line_height(Pixels(16.0))
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_link),
                    }),
            )
            .on_press(Message::ViewFullProfile)
            .interaction(iced::mouse::Interaction::Pointer),
        );
    }
    section.into()
}

/// Whether `bio` takes more than three lines `width` wide, estimated from its source text
/// (the original measures the drawn bio).
#[must_use]
pub fn bio_overflows(bio: &str, width: f32) -> bool {
    let lines: f32 = bio
        .lines()
        .map(|line| {
            let drawn = measure_text(line, crate::theme::fonts::FONT_SANS, BIO_SIZE);
            (drawn / width).ceil().max(1.0)
        })
        .sum();
    lines > BIO_LINES
}

/// `VoiceActivitySection` (popout: the first call; `VoiceActivityCard.module.css`): "In voice"
/// over the community, a chevron and the channel, on `--background-secondary`.
pub(crate) fn voice_activity<'a>(
    activities: &[VoiceActivity],
    streaming: bool,
) -> Element<'a, Message> {
    let Some(first) = activities.first() else {
        return Space::new().into();
    };
    let mut section = column![voice_card(first, streaming)].spacing(8);
    let more = activities.len() - 1;
    if more > 0 {
        let label = if more == 1 {
            "And 1 other call".to_owned()
        } else {
            format!("And {more} other calls")
        };
        section = section.push(text(label).size(12.0).font(FONT_SANS_SEMIBOLD).style(
            |theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            },
        ));
    }
    section.into()
}

/// One voice activity card: "In voice", or "Streaming" in `--status-danger` with the LIVE
/// badge while the user streams (`VoiceActivityCard.tsx:222-236`).
pub(crate) fn voice_card<'a>(activity: &VoiceActivity, streaming: bool) -> Element<'a, Message> {
    voice_card_with(
        activity,
        streaming,
        Message::Voice {
            guild_id: activity.guild_id,
            channel_id: activity.channel_id,
        },
        None,
    )
}

/// Shared card styling and context row for profiles and the Friends sidebar.
pub(crate) fn voice_card_with<'a, M: Clone + 'a>(
    activity: &VoiceActivity,
    streaming: bool,
    open: M,
    details: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let muted = |value: String| {
        text(value)
            .size(13.0)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            })
    };
    let icon = |name: IconName, size: f32| {
        svg(icons::svg(name))
            .width(size)
            .height(size)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            })
    };
    let mut context = row![].spacing(6).align_y(Center);
    if let Some(guild) = &activity.guild_name {
        context = context
            .push(muted(guild.clone()))
            .push(icon(IconName::CaretRightFill, 12.0));
    }
    context = context
        .push(icon(IconName::SpeakerHigh, 16.0))
        .push(muted(activity.channel_name.clone()));
    let context = mouse_area(container(context).clip(true))
        .on_press(open)
        .interaction(iced::mouse::Interaction::Pointer);
    let label: Element<'a, M> = if streaming {
        row![
            text("STREAMING")
                .size(12.0)
                .font(FONT_SANS_SEMIBOLD)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().status_danger),
                }),
            crate::widgets::live_badge::live_badge(
                crate::widgets::live_badge::LiveBadgeTone::Default
            )
        ]
        .spacing(6)
        .align_y(Center)
        .into()
    } else {
        text("IN VOICE")
            .size(12.0)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            })
            .into()
    };
    container(column![label, context].push(details).spacing(4))
        .width(Fill)
        .padding([12.0, 14.0])
        .style(voice_card_style)
        .into()
}

/// The voice activity card (`VoiceActivityCard.module.css:3-14`): `--background-secondary`
/// in a 1 px `--border-color` border (`:10`, whose fallback is never used; #1208).
fn voice_card_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(theme.colors().background_secondary.into()),
        border: border::rounded(6.0)
            .width(1.0)
            .color(theme.colors().border_color),
        ..container::Style::default()
    }
}

/// `UserProfileTimezoneInfo`: "Local time", the time, and how far it is from the viewer's.
pub(crate) fn local_time<'a>(time: &LocalTime) -> Element<'a, Message> {
    column![
        section_title(LOCAL_TIME_TITLE),
        date_text(&time.text),
        text(time.relative.clone())
            .size(12.0)
            .line_height(Pixels(16.0))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            })
    ]
    .spacing(2)
    .into()
}

/// The 16 px mark of a connection on its white tile (`.connectionCompactIcon`,
/// `.connectionIcon`): Bluesky's butterfly, else the globe of a domain.
fn connection_icon<'a>(connection: &ProfileConnection) -> Element<'a, Message> {
    let mark: Element<'a, Message> = if connection.kind == "bsky" {
        svg(icons::svg(IconName::Bluesky))
            .width(16)
            .height(16)
            .into()
    } else {
        svg(icons::svg(IconName::GlobeSimple))
            .width(16)
            .height(16)
            .style(|_: &Theme, _| svg::Style {
                color: Some(Color::BLACK),
            })
            .into()
    };
    container(mark)
        .padding(4)
        .style(|_: &Theme| container::Style {
            background: Some(Color::WHITE.into()),
            border: border::rounded(6.0),
            ..container::Style::default()
        })
        .into()
}

/// `UserProfileConnections variant="compact"`: a line, then a tile per account, its name as
/// the tooltip; a click opens its page.
fn connections_compact<'a>(connections: &[ProfileConnection]) -> Element<'a, Message> {
    let line = container(Space::new())
        .width(Fill)
        .height(1)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_hover.into()),
            ..container::Style::default()
        });
    let tiles = connections.iter().map(|connection| {
        let tile = mouse_area(connection_icon(connection))
            .on_press(Message::Link(connection.url.clone()))
            .interaction(iced::mouse::Interaction::Pointer);
        tooltip::tooltip_for(tile, &connection.name, iced::widget::tooltip::Position::Top).into()
    });
    column![
        container(line).padding([4, 0]),
        iced::widget::Row::with_children(tiles)
            .spacing(6)
            .wrap()
            .vertical_spacing(6)
    ]
    .spacing(8)
    .into()
}

/// `UserProfileConnections variant="cards"` (the full profile): "Connections" over two
/// columns of cards with the mark, the name and the external arrow.
pub(crate) fn connection_cards<'a>(connections: &[ProfileConnection]) -> Element<'a, Message> {
    let card = |connection: &ProfileConnection| -> Element<'a, Message> {
        let name = text(connection.name.clone())
            .size(14.0)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            });
        let arrow = svg(icons::svg(IconName::ArrowSquareOut))
            .width(16)
            .height(16)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            });
        let body = row![
            connection_icon(connection),
            container(name).width(Fill).clip(true),
            arrow
        ]
        .spacing(6)
        .align_y(Center);
        mouse_area(
            container(body)
                .width(Fill)
                .padding(12)
                .style(|theme: &Theme| {
                    let colors = theme.colors();
                    container::Style {
                        background: Some(colors.background_secondary.into()),
                        border: border::rounded(10.0)
                            .width(1.0)
                            .color(colors.background_modifier_accent),
                        ..container::Style::default()
                    }
                }),
        )
        .on_press(Message::Link(connection.url.clone()))
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
    };
    let mut grid = Column::new().spacing(8);
    for pair in connections.chunks(2) {
        let mut line = row![].spacing(8);
        for connection in pair {
            line = line.push(container(card(connection)).width(Length::FillPortion(1)));
        }
        if pair.len() == 1 {
            line = line.push(Space::new().width(Length::FillPortion(1)));
        }
        grid = grid.push(line);
    }
    column![section_title("Connections"), grid]
        .spacing(4)
        .into()
}

/// The chip of the community tag `user_id` wears (#1530), as a profile seen from `guild_id`
/// shows it (18 px), its badge from `media`.
#[must_use]
pub fn profile_chip(
    app: &App,
    user_id: Snowflake,
    guild_id: Option<Snowflake>,
    media: &media::State,
) -> Option<tag_chip::ChipArt> {
    let chip = flaxative_core::guild_tags::tag_chip(app, user_id, None, guild_id)?;
    let images = super::status_popout::images(media, super::status_popout::endpoints(app));
    Some(tag_chip::art(&chip, ChipSize::Cozy, images.as_ref()))
}

/// The chip of [`profile_chip`] as the profiles draw it, beside the display name.
pub fn chip_view<'a, M: 'a>(
    art: &tag_chip::ChipArt,
    on_press: impl Fn(Snowflake, Rectangle) -> M + 'a,
) -> Element<'a, M> {
    tag_chip::view(
        art,
        ChipSize::Cozy,
        |theme: &Theme| theme.colors().background_secondary,
        Some(on_press),
    )
}

/// Display name (with the community tag chip and the BOT tag), `username#tag`, pronouns.
fn names<'a>(model: &ProfilePopout, chip: Option<tag_chip::ChipArt>) -> Element<'a, Message> {
    let size = name_size(&model.display_name);
    let name_text = move |shown: String| {
        let name = text(shown)
            .size(size)
            .line_height(Pixels(NAME_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            });
        mouse_area(container(name).clip(true))
            .on_press(Message::ViewFullProfile)
            .interaction(iced::mouse::Interaction::Pointer)
    };
    let bot = model.bot.then(|| {
        container(
            text("BOT")
                .size(10.0)
                .font(FONT_SANS_SEMIBOLD)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_on_brand_primary),
                }),
        )
        .padding([1, 4])
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().brand_primary.into()),
            border: border::rounded(3.0),
            ..container::Style::default()
        })
    });
    // The community tag (#1530): the name cut first, then the chip dropped
    // ([`tag_chip::fit`]), in what the BOT tag leaves.
    let name: Element<'a, Message> = match chip {
        Some(art) => {
            let bot_width = if model.bot {
                measure_text("BOT", FONT_SANS_SEMIBOLD, 10.0).ceil() + 2.0 * 4.0 + 4.0
            } else {
                0.0
            };
            tag_chip::name_line_within(
                move |room| room - bot_width,
                model.display_name.clone(),
                FONT_SANS_MEDIUM,
                size,
                NAME_LINE_HEIGHT,
                Some(art),
                ChipSize::Cozy,
                |theme: &Theme| theme.colors().background_secondary,
                |guild_id, bounds| Message::OpenTagCard { guild_id, bounds },
                move |shown, _| name_text(shown).into(),
            )
        }
        None => name_text(model.display_name.clone()).into(),
    };
    let first = row![name].push(bot).spacing(4).align_y(Center);
    let tag = text(model.tag.clone())
        .size(TAG_SIZE)
        .line_height(Pixels(TAG_LINE_HEIGHT))
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let tag = mouse_area(tag)
        .on_press(Message::ViewFullProfile)
        .interaction(iced::mouse::Interaction::Pointer);
    let mut block = column![first, tag].width(Fill);
    if let Some(pronouns) = &model.pronouns {
        let pronouns = text(pronouns.clone())
            .size(PRONOUNS_SIZE)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            });
        block = block.push(column![
            space().height(4),
            boxed(Part::ProfileCardPronouns, pronouns)
        ]);
    }
    boxed(Part::ProfileCardInfo, block)
}

/// The emoji images a bio wants (still: a bio's custom emoji do not play), #295.
#[must_use]
pub fn bio_emoji_urls(app: &App, bio: &str) -> Vec<url::Url> {
    let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Vec::new();
    };
    rich_text::wanted(&rich_text::parse_bio(bio), endpoints)
}

/// The bio as Markdown, `lines` lines at most (all of it with `None`); its emoji as Twemoji
/// and custom emoji images once `media` has them (#295); `revealed` are its spoilers shown.
pub(crate) fn bio_view<'a>(
    bio: &str,
    app: &'a App,
    media: Option<&media::State>,
    lines: Option<f32>,
    revealed: &std::collections::BTreeSet<usize>,
) -> Element<'a, Message> {
    let nodes = rich_text::parse_bio(bio);
    let resolve_user =
        |id: Snowflake| flaxative_core::selectors::members::display_name(app, id, None);
    let resolve_channel = |id: Snowflake| {
        app.channels
            .by_id
            .get(&id)
            .and_then(|channel| channel.name.clone())
            .unwrap_or_else(|| "unknown".to_owned())
    };
    let resolve_role = |_: Snowflake| String::new();
    let resolve_role_color = |_: Snowflake| None;
    let ctx = rich_text::RenderCtx {
        resolve_user: &resolve_user,
        resolve_channel: &resolve_channel,
        resolve_role: &resolve_role,
        resolve_role_color: &resolve_role_color,
        revealed_spoilers: revealed,
        utc_offset: app.utc_offset(),
        // The store's clock, for relative `<t:…:R>` timestamps.
        now_unix: app.notif_settings.now().unix_millis() / 1000,
        // Its emoji as images, as the original's `UserProfileBio` (#295).
        emoji: super::messages::emoji_images(app, media),
        animate_emoji: false,
        // Not message text: the default size, the account's time formats and Visual
        // switches.
        display: rich_text::TextDisplay::markup(app),
    };
    let drawn =
        rich_text::rich_text_sized(&nodes, &ctx, BIO_SIZE, BIO_LINE_HEIGHT).map(|message| {
            match message {
                rich_text::Message::LinkClicked(url) => Message::Link(url),
                rich_text::Message::SpoilerToggled(index) => Message::Spoiler(index),
                // A bio's mentions are text (`parse_bio`), and it has no selection.
                rich_text::Message::UserMenu { .. }
                | rich_text::Message::UserPopout { .. }
                | rich_text::Message::Select(_) => Message::Nothing,
            }
        });
    let drawn = container(drawn).width(Fill);
    match lines {
        Some(lines) => drawn.max_height(BIO_LINE_HEIGHT * lines).clip(true).into(),
        None => drawn.into(),
    }
}

pub(crate) fn section_title<'a>(title: &str) -> Element<'a, Message> {
    text(title.to_owned())
        .size(SECTION_SIZE)
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        })
        .into()
}

pub(crate) fn date_text<'a>(date: &str) -> Element<'a, Message> {
    text(date.to_owned())
        .size(SECTION_SIZE)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_chat),
        })
        .into()
}

/// "Member since" with the account's and the membership's dates, or
/// "Fluxer member since" outside a guild.
pub(crate) fn member_since<'a>(since: &MemberSince, media: &media::State) -> Element<'a, Message> {
    match since {
        MemberSince::Account { date } => column![
            section_title(&format!("{PRODUCT_NAME} member since")),
            date_text(date)
        ]
        .spacing(SECTION_GAP)
        .into(),
        MemberSince::Guild {
            created,
            joined,
            guild_name,
            guild_icon,
            ..
        } => {
            // `FluxerIconMark`: the waves in `--brand-primary-fill` on a `--brand-primary` disc.
            let fluxer = container(
                svg(icons::svg(IconName::FluxerMark))
                    .width(DATE_ICON)
                    .height(DATE_ICON)
                    .style(|theme: &Theme, _| svg::Style {
                        color: Some(theme.colors().brand_primary_fill),
                    }),
            )
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().brand_primary.into()),
                border: border::rounded(DATE_ICON / 2.0),
                ..container::Style::default()
            });
            let icon: Element<'a, Message> = match guild_icon
                .as_deref()
                .and_then(|icon| media.image(icon, Animate::No))
            {
                Some(handle) => image(handle)
                    .width(DATE_ICON)
                    .height(DATE_ICON)
                    .border_radius(crate::theme::view_corner(DATE_ICON / 2.0))
                    .into(),
                None => container(
                    text(super::acronym(guild_name))
                        .size(7.0)
                        .font(FONT_SANS_SEMIBOLD),
                )
                .center(DATE_ICON)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_secondary.into()),
                    border: border::rounded(DATE_ICON / 2.0),
                    ..container::Style::default()
                })
                .into(),
            };
            let date = |icon: Element<'a, Message>, value: &str| {
                row![icon, date_text(value)].spacing(8).align_y(Center)
            };
            column![
                section_title("Member since"),
                row![date(fluxer.into(), created), date(icon, joined)].spacing(16)
            ]
            .spacing(SECTION_GAP)
            .into()
        }
    }
}

/// The member whose roles the viewer may manage from the roles section: the community
/// and the user, when the viewer has MANAGE_ROLES there (#217).
#[must_use]
pub fn managed_by_viewer(model: &ProfilePopout) -> Option<(Snowflake, Snowflake)> {
    model
        .guild_id
        .filter(|_| model.can_manage_roles)
        .map(|guild_id| (guild_id, model.user_id))
}

/// The signed-in member may choose from configured sections in their own profile.
#[must_use]
pub fn self_assignable_by_viewer(model: &ProfilePopout) -> Option<(Snowflake, Snowflake)> {
    model
        .guild_id
        .filter(|_| model.can_self_assign_roles)
        .map(|guild_id| (guild_id, model.user_id))
}

/// `.assignRoleButtonIcon`: a 1 rem plus.
const ADD_ROLE_ICON: f32 = 16.0;
/// `.roleRemoveIconContainer`: 0.625 rem.
const REMOVE_ROLE_ICON: f32 = 10.0;

/// The roles section (`UserProfileRoles`): its title, with the "Add role" button at the end
/// when `manage` names the member (#217), then the pills or [`NO_ROLES`].
///
/// [`NO_ROLES`]: flaxative_core::selectors::profile::NO_ROLES
pub(crate) fn roles<'a>(
    roles: &[ProfileRole],
    manage: Option<(Snowflake, Snowflake)>,
    self_assignable: Option<(Snowflake, Snowflake)>,
) -> Element<'a, Message> {
    // `.rolesEmpty`: 0.75rem, italic, light, `--text-tertiary` (#217).
    let body: Element<'a, Message> = if roles.is_empty() {
        text(flaxative_core::selectors::profile::NO_ROLES)
            .size(12.0)
            .line_height(Pixels(16.0))
            .font(iced::Font {
                weight: iced::font::Weight::Light,
                style: iced::font::Style::Italic,
                ..crate::theme::fonts::FONT_SANS
            })
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            })
            .into()
    } else {
        iced::widget::Row::with_children(
            roles
                .iter()
                .map(|role| {
                    let remove = manage
                        .filter(|_| role.removable)
                        .map(|(guild_id, user_id)| Message::RemoveRole {
                            guild_id,
                            user_id,
                            role_id: role.id,
                        });
                    pill(role, remove)
                })
                .collect::<Vec<_>>(),
        )
        .spacing(PILL_GAP)
        .wrap()
        .vertical_spacing(PILL_GAP)
        .into()
    };
    // `.rolesHeader`: the title and the button at either end.
    let add = manage.or(self_assignable);
    let header: Element<'a, Message> = match add {
        Some((guild_id, user_id)) => row![
            section_title("Roles"),
            space::horizontal(),
            add_role_button(guild_id, user_id)
        ]
        .align_y(Center)
        .into(),
        None => section_title("Roles"),
    };
    column![header, body].spacing(SECTION_GAP).into()
}

/// "Add role" (`AddRoleButton`): a plus in `--text-tertiary`, `--text-primary` under the
/// pointer, with its tooltip; a click opens the roles menu under it.
fn add_role_button<'a>(guild_id: Snowflake, user_id: Snowflake) -> Element<'a, Message> {
    let plus = |hovered: bool| -> Element<'a, Message> {
        svg(icons::svg(IconName::Plus))
            .width(ADD_ROLE_ICON)
            .height(ADD_ROLE_ICON)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(if hovered {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_tertiary
                }),
            })
            .into()
    };
    let button = popout::trigger(
        iced::widget::hover(plus(false), plus(true)),
        move |bounds| Message::AddRole {
            guild_id,
            user_id,
            bounds,
        },
    );
    tooltip::tooltip_for(
        button,
        flaxative_core::selectors::profile::ADD_ROLE,
        iced::widget::tooltip::Position::Top,
    )
    .into()
}

/// A role pill with its colour dot. With `remove`, the dot turns into the "Remove role
/// {name}" button while the pointer is over the pill: an X in black or white, whichever
/// reads better on the role's colour (`getBestContrastColor`).
fn pill<'a>(role: &ProfileRole, remove: Option<Message>) -> Element<'a, Message> {
    match remove {
        Some(remove) => iced::widget::hover(
            pill_layer(role, None),
            pill_layer(role, Some((remove, role.name.clone()))),
        ),
        None => pill_layer(role, None),
    }
}

/// The pill; with `remove` (the hover layer) its dot carries the X and the button.
fn pill_layer<'a>(role: &ProfileRole, remove: Option<(Message, String)>) -> Element<'a, Message> {
    let color = if role.color == 0 {
        NO_ROLE_COLOR
    } else {
        rgb(role.color)
    };
    let dot = container(Space::new())
        .width(PILL_DOT)
        .height(PILL_DOT)
        .style(move |_: &Theme| container::Style {
            background: Some(color.into()),
            border: border::rounded(PILL_DOT / 2.0),
            ..container::Style::default()
        });
    let dot: Element<'a, Message> = match remove {
        Some((message, name)) => {
            let ink = if contrast_is_black(role.color) {
                Color::BLACK
            } else {
                Color::WHITE
            };
            let x = container(
                svg(icons::svg(IconName::X))
                    .width(REMOVE_ROLE_ICON)
                    .height(REMOVE_ROLE_ICON)
                    .style(move |_: &Theme, _| svg::Style { color: Some(ink) }),
            )
            .center(PILL_DOT);
            let button = mouse_area(stack![dot, x])
                .on_press(message)
                .interaction(iced::mouse::Interaction::Pointer);
            tooltip::tooltip_for(
                button,
                &flaxative_core::selectors::profile::remove_role_label(&name),
                iced::widget::tooltip::Position::Top,
            )
            .into()
        }
        None => dot.into(),
    };
    let name = container(
        text(role.name.clone())
            .size(PILL_TEXT)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .max_width(PILL_NAME_MAX)
    .clip(true);
    container(row![dot, name].spacing(PILL_GAP).align_y(Center))
        .height(PILL_HEIGHT)
        .padding(PILL_PADDING)
        .align_y(Center)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_primary.into()),
                border: border::rounded(PILL_RADIUS)
                    .width(1.0)
                    .color(colors.background_header_secondary),
                ..container::Style::default()
            }
        })
        .into()
}

/// `getBestContrastColor` (`ColorUtils.ts:54-71`): black on a light colour (and on no
/// colour), white on a dark one, by the WCAG relative luminance.
#[must_use]
pub fn contrast_is_black(color: u32) -> bool {
    if color == 0 {
        return true;
    }
    let linear = |channel: u32| {
        #[expect(clippy::cast_precision_loss, reason = "a byte")]
        let value = (channel & 0xff) as f32 / 255.0;
        if value <= 0.039_28 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance =
        0.2126 * linear(color >> 16) + 0.7152 * linear(color >> 8) + 0.0722 * linear(color);
    luminance > 0.5
}

/// `WarningAlert`: the bar, the icon and the text in `--alert-warning-color`.
pub(crate) fn alert<'a>(notice: &str) -> Element<'a, Message> {
    let bar = container(Space::new())
        .width(ALERT_BAR)
        .height(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().alert_warning_color.into()),
            border: border::rounded(ALERT_BAR),
            ..container::Style::default()
        });
    let icon = svg(icons::svg(IconName::Warning))
        .width(16)
        .height(16)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().alert_warning_color),
        });
    let body = text(notice.to_owned())
        .size(ALERT_TEXT)
        .line_height(1.4)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    row![
        bar,
        container(row![icon, body].spacing(8)).padding(Padding {
            top: 6.0,
            right: 12.0,
            bottom: 6.0,
            left: 12.0,
        })
    ]
    .height(Length::Shrink)
    .into()
}

fn footer<'a>(model: &ProfilePopout) -> Option<Element<'a, Message>> {
    let (label, glyph, message) = match model.action? {
        ProfileAction::Message => (
            "Message",
            IconName::ChatTeardrop,
            Message::Message(model.user_id),
        ),
        ProfileAction::EditProfile => {
            ("Edit profile", IconName::PencilSimple, Message::EditProfile)
        }
    };
    let content = row![
        svg(icons::svg(glyph))
            .width(16)
            .height(16)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().button_primary_text),
            }),
        text(label)
            .size(13)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().button_primary_text),
            })
    ]
    .spacing(6)
    .align_y(Center);
    let button = iced::widget::button(container(content).center_x(Fill).center_y(Fill))
        .width(Fill)
        .height(BUTTON_HEIGHT)
        .padding([6, 10])
        .on_press(message)
        .style(crate::theme::palette::button::primary);
    Some(container(button).padding(FOOTER_PADDING).width(Fill).into())
}

/// Keep the known identity visible during a cold profile request.
fn skeleton<'a>(
    header: Element<'a, Message>,
    identity: Element<'a, Message>,
) -> Element<'a, Message> {
    let block = |width: Length, height: f32, alt: bool| -> Element<'a, Message> {
        container(Space::new())
            .width(width)
            .height(height)
            .style(move |theme: &Theme| container::Style {
                background: Some(
                    if alt {
                        theme.colors().background_secondary_alt
                    } else {
                        theme.colors().background_tertiary
                    }
                    .into(),
                ),
                border: border::rounded(4.0),
                ..container::Style::default()
            })
            .into()
    };
    let lines = column![
        identity,
        space().height(8),
        block(Length::Fixed(90.0), 14.0, true),
        block(Fill, 40.0, false),
        space().height(8),
        block(Length::Fixed(90.0), 14.0, true),
        row![
            block(Length::Fixed(64.0), PILL_HEIGHT, false),
            block(Length::Fixed(80.0), PILL_HEIGHT, false),
            block(Length::Fixed(56.0), PILL_HEIGHT, false)
        ]
        .spacing(PILL_GAP),
    ]
    .spacing(8);
    let footer = container(block(Fill, BUTTON_HEIGHT, true)).padding(FOOTER_PADDING);
    container(
        column![
            header,
            container(lines).padding(CONTENT_PADDING).width(Fill),
            space().height(Fill),
            footer
        ]
        .spacing(CARD_GAP),
    )
    .height(SKELETON_HEIGHT - 2.0 * BORDER - CARD_BOTTOM)
    .into()
}

/// A `0xRRGGBB` colour.
pub(crate) fn rgb(color: u32) -> Color {
    palette::server_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `border: 0.0625rem solid var(--border-color, rgba(255, 255, 255, 0.04))`
    /// (`VoiceActivityCard.module.css:10`): `--border-color` is defined in every theme, so the
    /// fallback is never drawn (#1208).
    #[test]
    fn the_voice_card_border_is_the_border_token_in_every_theme() {
        for theme in [Theme::DARK, Theme::LIGHT, Theme::COAL, Theme::DARK_LEGACY] {
            let style = voice_card_style(&theme);
            assert_eq!(
                style.border.color,
                theme.colors().border_color,
                "{:?}",
                theme.id()
            );
            assert!((style.border.width - 1.0).abs() < f32::EPSILON);
        }
    }
}
