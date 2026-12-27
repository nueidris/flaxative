//! The invite accept modal (Daily use spec §3.6;
//! `fork:fluxer_app/src/features/invite/components/modals/InviteAcceptModal.{tsx,module.css}`,
//! its header `auth/flow/InviteHeader.tsx` and `AuthErrorState.tsx` on
//! `AuthPageStyles.module.css`), opened by a click on an invite link
//! (`UserAction::OpenExternal`, which the store turns into the modal), and the error modal of
//! a failed accept over it (`InviteCommands.tsx:110-183`).
//!
//! ```text
//! +--------------------------------------------------------------+  65 rem x 48.75 rem at most,
//! |                                                         (x) |  --brand-primary behind
//! |          +--------------------------------------+           |
//! |          |                (FK)                  |           |  80 px icon
//! |          |      You've been invited to join     |           |
//! |          |               Forked                 |           |  20 px bold
//! |          |      * 4 online   * 12 members       |           |
//! |          |          [ Join community ]          |           |
//! |          +--------------------------------------+           |  35 rem card
//! +--------------------------------------------------------------+
//! ```
//!
//! Header variants: a guild ("You've been invited to join", its name, online and member
//! counts), a group DM ("You've been invited to join a group DM by", the inviter's 80 px
//! avatar and name, the member count), loading (a spinner's place), and "Invite not found" /
//! "This invite may have expired or been deleted." with the question mark. The button is
//! "Join community", "Join group DM", "Go to community" or "Invites paused" (with the paused
//! or raid notice under the header). "This community is for adults only." comes as the error
//! modal of the server's `GUILD_VISIT_AGE_RESTRICTED`: the invite does not say whether a
//! community is for adults, so the notice cannot show before the accept.
//!
//! The X (disabled while the accept is out), a click beside the modal and Escape send
//! [`InviteAction::Close`], which closes the error modal first. Behind the card, on
//! `--brand-primary`: a community's splash once loaded (`.splashImage`: cover, anchored at
//! its bottom centre, #632), else the original's pattern (`.patternImage`: `i-like-food.svg`
//! tiled at 16.25 rem, white at 6 %); nothing over the brand colour while the splash loads.

use flaxative_core::invites::{
    self, AcceptBody, AcceptModal, InviteAcceptModel, InviteButton, InviteErrorModal,
};
use flaxative_core::{App, InviteAction, UserAction};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{
    Column, button, column, container, mouse_area, opaque, row, space, stack, svg, text,
};
use iced::{Center, Color, Fill, Padding, Shadow, Vector, border};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::message_content::invite::{Pictures, guild_picture, inviter_avatar};
use crate::widgets::{avatar, button as buttons, modal};

/// `.root { width: min(65rem, …); height: min(48.75rem, …); border-radius: 1rem }`, with
/// `calc(100vw - 3rem)` as the margin.
pub const ROOT_WIDTH: f32 = 1040.0;
pub const ROOT_HEIGHT: f32 = 780.0;
const ROOT_MARGIN: f32 = 24.0;
const ROOT_RADIUS: f32 = 16.0;
/// `.card { width: min(35rem, …); border-radius: 1.125rem }`, `.cardInner { gap: 1rem;
/// padding: 1.875rem }`.
pub const CARD_WIDTH: f32 = 560.0;
const CARD_RADIUS: f32 = 18.0;
const CARD_GAP: f32 = 16.0;
const CARD_PADDING: f32 = 30.0;
/// `.stateHost { min-height: 22.5rem }`.
const STATE_MIN_HEIGHT: f32 = 360.0;
/// `.entityIconWrapper { 5rem }`, `.errorIcon { 5rem }`, `.errorIconSvg { 2.5rem }`.
const ENTITY_ICON: f32 = 80.0;
const ERROR_SVG: f32 = 40.0;
/// `.entityHeader { gap: 0.75rem }`, `.entityDetails { gap: 0.25rem }`,
/// `.entityStats { gap: 1rem }`, `.errorContainer { gap: 1rem }`.
const HEADER_GAP: f32 = 12.0;
const DETAILS_GAP: f32 = 4.0;
const STATS_GAP: f32 = 16.0;
/// `.entityText`, `.statText`, `.disabledText { font-size: 0.875rem }`.
const SMALL: f32 = 14.0;
/// `.entityTitle`, `.errorTitle { font-size: 1.25rem }`.
const TITLE: f32 = 20.0;
/// `.onlineDot { 0.625rem }`; `--count-indicator-gap`.
const DOT: f32 = 10.0;
const DOT_GAP: f32 = 6.0;
/// `.insetCloseButtonContainer { top: 0.75rem; right: 0.75rem }`, `.insetCloseButton
/// { 2.5rem }`.
const CLOSE_INSET: f32 = 12.0;
const CLOSE_SIZE: f32 = 40.0;
const CLOSE_ICON: f32 = 20.0;

/// What the user did in the modal or its error modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// The primary button.
    Accept(String),
    /// The X, a click beside the modal, Escape; the error modal's X.
    Close,
}

impl From<Message> for InviteAction {
    fn from(message: Message) -> Self {
        match message {
            Message::Accept(code) => Self::Accept(code),
            Message::Close => Self::Close,
        }
    }
}

/// The modals the store asks for; `None` when neither is open.
#[must_use]
pub fn model(app: &App) -> Option<InviteAcceptModel> {
    let model = invites::invite_accept_modal(app);
    (model.modal.is_some() || model.error.is_some()).then_some(model)
}

/// What the store has to hear of `message`.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    vec![UserAction::Invite(message.into())]
}

/// `base` with the accept modal and, over it, the error modal.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &InviteAcceptModel,
    pictures: Pictures<'_>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    let mut screen = base;
    if let Some(modal) = &model.modal {
        let layer = stack![
            opaque(
                mouse_area(
                    container(space().width(Fill).height(Fill))
                        .style(crate::widgets::modal::backdrop_style)
                )
                .on_press(close.clone())
            ),
            container(opaque(view(modal, pictures).map(wrap.clone())))
                .padding(ROOT_MARGIN)
                .center(Fill),
        ];
        screen = stack![
            screen,
            crate::screens::main::screenshare::picker::on_escape(layer.into(), Some(close.clone()))
        ]
        .into();
    } else {
        // Each layer a stack, open or not (#552).
        screen = crate::widgets::covered::alone(screen);
    }
    match &model.error {
        Some(error) => error_over(screen, error, close),
        None => crate::widgets::covered::alone(screen),
    }
}

/// The error modal: the original's `GenericErrorModal` and its dedicated modals, as an
/// alert with the title, the X and the text.
fn error_over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    error: &InviteErrorModal,
    close: M,
) -> Element<'a, M> {
    let card = modal::card(
        &error.title,
        Some(close.clone()),
        modal::description(error.message.clone()),
        Vec::new(),
        modal::SMALL,
    );
    modal::over(base, card, close)
}

/// The modal itself: the brand background, the card in the middle and the inset X.
#[must_use]
pub fn view<'a>(model: &AcceptModal, pictures: Pictures<'_>) -> Element<'a, Message> {
    let card = container(body(model, pictures))
        .width(Fill)
        .max_width(CARD_WIDTH)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.scale_alpha(0.86).into()),
                border: border::rounded(CARD_RADIUS)
                    .width(1.0)
                    .color(colors.background_modifier_accent.scale_alpha(0.7)),
                shadow: Shadow {
                    color: palette::shadow(0.28),
                    offset: Vector::new(0.0, 24.0),
                    blur_radius: 60.0,
                },
                ..container::Style::default()
            }
        });
    let mut close = button(
        svg(icons::svg(IconName::X))
            .width(CLOSE_ICON)
            .height(CLOSE_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .width(CLOSE_SIZE)
    .height(CLOSE_SIZE)
    .padding((CLOSE_SIZE - CLOSE_ICON) / 2.0)
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = matches!(status, button::Status::Disabled);
        let background = colors
            .background_secondary
            .scale_alpha(if hovered { 0.75 } else { 0.55 });
        let border_alpha = if hovered { 0.95 } else { 0.7 };
        let fade = if disabled { 0.55 } else { 1.0 };
        button::Style {
            background: Some(background.scale_alpha(fade).into()),
            border: border::rounded(f32::MAX).width(1.0).color(
                colors
                    .background_modifier_accent
                    .scale_alpha(border_alpha * fade),
            ),
            ..button::Style::default()
        }
    });
    if !model.accepting {
        close = close.on_press(Message::Close);
    }
    let root = stack![
        background(model, pictures),
        container(card).padding(CARD_GAP + 8.0).center(Fill),
        container(close)
            .width(Fill)
            .align_right(Fill)
            .padding(CLOSE_INSET),
    ];
    container(root)
        .width(Fill)
        .height(Fill)
        .max_width(ROOT_WIDTH)
        .max_height(ROOT_HEIGHT)
        .clip(true)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.brand_primary.into()),
                border: border::rounded(ROOT_RADIUS)
                    .width(1.0)
                    .color(colors.background_header_secondary),
                shadow: Shadow {
                    color: palette::shadow(0.16),
                    offset: Vector::new(0.0, 16.0),
                    blur_radius: 40.0,
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// `.patternImage { background-size: 16.25rem }`: one tile of the pattern.
pub const PATTERN_TILE: f32 = 260.0;
/// `.patternImage { opacity: 0.06; filter: invert(1) }` of black art: white at 6 %.
const PATTERN_ALPHA: f32 = 0.06;

/// What is behind the card (`.background`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// The community's splash, at this URL.
    Splash(url::Url),
    /// The pattern: no splash.
    Pattern,
}

/// What `model` has behind its card: a guild invite's splash, else the pattern
/// (`InviteAcceptModal.tsx` `splashUrl`).
#[must_use]
pub fn backdrop(model: &AcceptModal, endpoints: Option<&fluxer_proto::Endpoints>) -> Backdrop {
    let splash = match &model.body {
        AcceptBody::Guild {
            guild_id, splash, ..
        } => endpoints.and_then(|endpoints| {
            flaxative_core::guild_splash(endpoints, *guild_id, splash.as_deref())
        }),
        _ => None,
    };
    splash.map_or(Backdrop::Pattern, |image| Backdrop::Splash(image.still))
}

/// The splash (cover, bottom centre) or the tiled pattern, over the brand colour.
fn background<'a>(model: &AcceptModal, pictures: Pictures<'_>) -> Element<'a, Message> {
    match backdrop(model, pictures.endpoints) {
        Backdrop::Splash(_) => {
            let handle = pictures
                .endpoints
                .zip(pictures.media)
                .and_then(|(endpoints, media)| {
                    let AcceptBody::Guild {
                        guild_id, splash, ..
                    } = &model.body
                    else {
                        return None;
                    };
                    let image =
                        flaxative_core::guild_splash(endpoints, *guild_id, splash.as_deref())?;
                    media.image(&image, crate::screens::main::media::Animate::No)
                });
            match handle {
                Some(handle) => iced::widget::responsive(move |size| {
                    let mut picture = iced::widget::image(handle.clone())
                        .width(Fill)
                        .height(Fill)
                        .content_fit(iced::ContentFit::Cover);
                    if size.height > 0.0
                        && let Some(region) = bottom_centre_crop(&handle, size.width / size.height)
                    {
                        picture = picture.crop(region);
                    }
                    picture.into()
                })
                .into(),
                None => space().width(Fill).height(Fill).into(),
            }
        }
        Backdrop::Pattern => {
            static PATTERN: std::sync::OnceLock<svg::Handle> = std::sync::OnceLock::new();
            let handle = PATTERN
                .get_or_init(|| {
                    svg::Handle::from_memory(
                        include_bytes!("../../../../assets/patterns/i-like-food.svg").as_slice(),
                    )
                })
                .clone();
            // Enough tiles for the largest root (65 rem × 48.75 rem), clipped by it.
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "small positive constants"
            )]
            let (across, down) = (
                (ROOT_WIDTH / PATTERN_TILE).ceil() as usize,
                (ROOT_HEIGHT / PATTERN_TILE).ceil() as usize,
            );
            let tile = move || -> Element<'a, Message> {
                svg(handle.clone())
                    .width(PATTERN_TILE)
                    .height(PATTERN_TILE)
                    .style(|_: &Theme, _| svg::Style {
                        color: Some(Color::WHITE.scale_alpha(PATTERN_ALPHA)),
                    })
                    .into()
            };
            let rows = (0..down)
                .map(|_| iced::widget::Row::with_children((0..across).map(|_| tile())).into());
            container(Column::with_children(rows))
                .width(Fill)
                .height(Fill)
                .clip(true)
                .into()
        }
    }
}

/// The region of `handle` that a box of `aspect` (width over height) shows of it covered
/// and anchored at its bottom centre (`background-size: cover; background-position: center
/// bottom`); `None` for a picture that is not decoded pixels.
#[must_use]
pub fn bottom_centre_crop(
    handle: &iced::widget::image::Handle,
    aspect: f32,
) -> Option<iced::Rectangle<u32>> {
    let mut region = crate::screens::main::sidebar::top_centre_crop(handle, aspect)?;
    let iced::widget::image::Handle::Rgba { height, .. } = handle else {
        return None;
    };
    region.y = height.saturating_sub(region.height);
    Some(region)
}

/// The card's content for each state.
fn body<'a>(model: &AcceptModal, pictures: Pictures<'_>) -> Element<'a, Message> {
    let inner = |content: Column<'a, Message, Theme>| -> Element<'a, Message> {
        content
            .spacing(CARD_GAP)
            .padding(CARD_PADDING)
            .width(Fill)
            .align_x(Center)
            .into()
    };
    let state_host = |content: Element<'a, Message>| -> Element<'a, Message> {
        container(content)
            .width(Fill)
            .height(STATE_MIN_HEIGHT)
            .padding(CARD_PADDING)
            .center(Fill)
            .into()
    };
    match &model.body {
        // `AuthLoadingState`: the spinner's place.
        AcceptBody::Loading => state_host(space().into()),
        AcceptBody::NotFound => state_host(
            column![
                container(
                    svg(icons::svg(IconName::Question))
                        .width(ERROR_SVG)
                        .height(ERROR_SVG)
                        .style(|theme: &Theme, _| svg::Style {
                            color: Some(theme.colors().text_tertiary),
                        }),
                )
                .center(ENTITY_ICON)
                .style(|theme: &Theme| disc(theme.colors().background_tertiary)),
                text(invites::INVITE_NOT_FOUND_TITLE)
                    .size(TITLE)
                    .font(FONT_SANS_SEMIBOLD)
                    .align_x(Center)
                    .style(palette::text::default),
                text(invites::INVITE_NOT_FOUND_TEXT)
                    .size(SMALL)
                    .align_x(Center)
                    .style(tertiary),
            ]
            .spacing(CARD_GAP)
            .align_x(Center)
            .into(),
        ),
        AcceptBody::Guild {
            heading,
            guild_id,
            name,
            icon,
            online_text,
            members_text,
            notice,
            button,
            ..
        } => {
            let header = entity(
                guild_picture(*guild_id, name, icon.as_deref(), ENTITY_ICON, pictures),
                heading.clone(),
                Some(name.clone()),
                vec![
                    stat(online_text.clone(), true),
                    stat(members_text.clone(), false),
                ],
            );
            let mut content = Column::new().push(header);
            if let Some(notice) = notice {
                content = content.push(
                    text(notice.clone())
                        .size(SMALL)
                        .line_height(LineHeight::Relative(1.5))
                        .align_x(Center)
                        .width(Fill)
                        .style(tertiary),
                );
            }
            inner(content.push(action(button, &model.code)))
        }
        AcceptBody::Group {
            heading,
            inviter,
            members_text,
            button,
            ..
        } => {
            let icon: Element<'a, Message> = match inviter {
                Some(inviter) => avatar::view_on(
                    inviter_avatar(inviter, pictures),
                    ENTITY_ICON,
                    None,
                    Color::TRANSPARENT,
                ),
                None => space().into(),
            };
            let name = inviter.as_ref().map(|user| {
                user.global_name
                    .clone()
                    .unwrap_or_else(|| user.username.clone())
            });
            let header = entity(
                icon,
                heading.clone(),
                name,
                vec![stat(members_text.clone(), false)],
            );
            inner(Column::new().push(header).push(action(button, &model.code)))
        }
    }
}

/// `.entityHeader`: the icon, the eyebrow, the name and the counts, centred.
fn entity<'a>(
    icon: Element<'a, Message>,
    heading: String,
    name: Option<String>,
    stats: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut details = Column::new().spacing(DETAILS_GAP).align_x(Center).push(
        text(heading)
            .size(SMALL)
            .align_x(Center)
            .style(palette::text::secondary),
    );
    if let Some(name) = name {
        details = details.push(
            text(name)
                .size(TITLE)
                .font(FONT_SANS_BOLD)
                .wrapping(Wrapping::WordOrGlyph)
                .align_x(Center)
                .style(palette::text::default),
        );
    }
    details = details.push(iced::widget::Row::with_children(stats).spacing(STATS_GAP));
    column![icon, details]
        .spacing(HEADER_GAP)
        .align_x(Center)
        .width(Fill)
        .into()
}

/// "{n} online" with the green dot, or "{n} members" with the grey one.
fn stat<'a>(label: String, online: bool) -> Element<'a, Message> {
    let dot = container(space())
        .width(DOT)
        .height(DOT)
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            disc(if online {
                colors.status_online
            } else {
                colors.text_tertiary_secondary
            })
        });
    row![dot, text(label).size(SMALL).style(tertiary)]
        .spacing(DOT_GAP)
        .align_y(Center)
        .into()
}

/// The primary button (`.actions`: centred, its own width).
fn action<'a>(model: &InviteButton, code: &str) -> Element<'a, Message> {
    let button = buttons::primary(&model.label).width(iced::Shrink);
    let button = if model.enabled {
        button.on_press(Message::Accept(code.to_owned()))
    } else {
        button
    };
    container(button)
        .center_x(Fill)
        .padding(Padding::ZERO)
        .into()
}

fn disc(color: Color) -> container::Style {
    container::Style {
        background: Some(color.into()),
        border: border::rounded(f32::MAX),
        ..container::Style::default()
    }
}

fn tertiary(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_tertiary),
    }
}
