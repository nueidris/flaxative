//! What the client draws of each declaration. The report calls nothing else applied, so this
//! has to change together with the views.

use super::report::Status;
use super::selector::Pseudo;
use super::style::{Blend, Content, Direction, Display, Justify, LineStyle, ListMarker, Style};
use super::tree::{Part, States};
use super::value::{Filter, Image, Length, Shadow, Size};

pub type Verdict = (Status, &'static str);

const APPLIED: Verdict = (Status::Applied, "");
pub const NOT_DRAWN: Verdict = (Status::NoCounterpart, "not drawn from themes yet");
/// For a part that never exists here, so that nothing is missing where it is not drawn.
pub const NO_SCREEN: Verdict = (Status::NoCounterpart, "the client has no such screen");

fn exact(exact: bool, otherwise: &'static str) -> Verdict {
    if exact {
        APPLIED
    } else {
        (Status::Approximated, otherwise)
    }
}

/// How the client draws a part.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Drawing {
    /// Its look and its `:hover` look, with the transition between them.
    Panel,
    /// Its look, its `:hover` look and the looks of its own states, each at once.
    Control,
    /// Its look alone.
    Surface,
    /// Its corners and one line around it, also for each presence.
    Avatar,
    /// Nothing at all: it only holds other parts.
    Bare,
}

const fn drawing(part: Part) -> Option<Drawing> {
    match part {
        Part::GuildRail
        | Part::UserArea
        | Part::GuildNavbar
        | Part::DmList
        | Part::ChannelHeader
        | Part::Messages
        | Part::Composer
        | Part::MemberList
        | Part::SearchPanel
        | Part::ThreadHeader
        | Part::ThreadPanel
        | Part::ForumPosts
        | Part::FriendsContent
        | Part::MembersPage
        | Part::SearchMessage
        | Part::CallView
        | Part::CallBanner
        | Part::CompactCall
        | Part::ProfileCardStatus => Some(Drawing::Panel),
        Part::SecondaryButton
        | Part::DmItem
        | Part::ChannelItem
        | Part::Reaction
        | Part::ForumPost
        | Part::ForwardSource
        | Part::Input => Some(Drawing::Control),
        Part::ModalBackdrop
        | Part::Modal
        | Part::ContextMenu
        | Part::Submenu
        | Part::Inbox
        | Part::Pins
        | Part::ThreadBrowser
        | Part::SearchPopout
        | Part::ExpressionPicker
        | Part::ExpressionContent
        | Part::Tooltip
        | Part::Autocomplete
        | Part::MessageActions
        | Part::JumpToPresent
        | Part::Toast
        | Part::LiveBadge
        | Part::ProfileCard
        | Part::ProfileCardAvatar
        | Part::ProfileCardInfo
        | Part::ProfileCardPronouns
        | Part::ProfileModal
        | Part::ProfileModalAvatar
        | Part::ProfileModalContent
        | Part::ProfileBio
        | Part::SettingsSidebar
        | Part::SettingsContent
        | Part::SearchResults
        | Part::Embed
        | Part::Attachment
        | Part::Blockquote
        | Part::BlockquoteBar
        | Part::MentionedMessage
        | Part::TypingSlot
        | Part::SlowmodeSlot
        | Part::Chat
        | Part::ComposerInput
        | Part::ChannelHeaderInner
        | Part::Friends
        | Part::Forum
        | Part::TitleBar
        | Part::App
        | Part::AppLayout
        | Part::ChannelEmpty => Some(Drawing::Surface),
        Part::Avatar | Part::ProfileCardAvatarImage | Part::ProfileModalAvatarImage => {
            Some(Drawing::Avatar)
        }
        Part::GuildsLayout
        | Part::GuildsContent
        | Part::GuildsContentInner
        | Part::Frame
        | Part::GuildLayout
        | Part::GuildLayoutContent
        | Part::GuildMain
        | Part::DmLayout
        | Part::DmListColumn
        | Part::ChannelLayout
        | Part::ChannelGrid
        | Part::ThreadSplit
        | Part::FriendsColumn
        | Part::MessagesFade => Some(Drawing::Bare),
        _ => None,
    }
}

/// What becomes of `property` on `part`, or on its pseudo-element, where `style` already holds
/// its value.
pub fn drawn(
    part: Part,
    states: States,
    pseudo: Option<Pseudo>,
    property: &str,
    style: &Style,
) -> Verdict {
    if matches!(property, "container" | "container-name") {
        return APPLIED;
    }
    // The menu of a community opens as a context menu here, never from its header.
    if matches!(part, Part::GuildUnavailable | Part::GuildMenu) {
        return NO_SCREEN;
    }
    if property.ends_with("backdrop-filter")
        && style
            .backdrop_filter
            .is_some_and(|filter| filter != Filter::NONE)
    {
        let popup = part.floats() && drawing(part).is_some();
        return if popup && states == States::NONE && pseudo.is_none() {
            (
                Status::Applied,
                "without a GPU, a denser background stands in for the blur",
            )
        } else {
            (Status::Unsupported, "blurring what is behind a part")
        };
    }
    let idle = states == States::NONE;
    if matches!(property, "transform" | "rotate") {
        let quarter = (style.turn().rem_euclid(180.0) - 90.0).abs() < 1.0;
        return if holds_communities(part) && idle && pseudo.is_none() && quarter {
            (Status::Approximated, "the communities stand in a row")
        } else {
            (Status::Unsupported, "moving, turning or scaling a part")
        };
    }
    match pseudo {
        Some(pseudo) if part == Part::Body && idle => return picture(pseudo, property, style),
        Some(Pseudo::After) if idle && drawing(part) == Some(Drawing::Panel) => {
            return label(property, style);
        }
        Some(_) => return NOT_DRAWN,
        None => {}
    }
    if idle && let Some(verdict) = space(part, property, style) {
        return verdict;
    }
    match (part, property) {
        (Part::Html | Part::Body, "background" | "background-color") if idle => exact(
            !has_image(style),
            "only its colour fills the window behind the client",
        ),
        (Part::Html | Part::Body, "font-family") if idle => (
            Status::Approximated,
            "comes from font files you choose or a font installed here",
        ),
        (Part::Html | Part::Body, "font-weight") if idle => (
            Status::Approximated,
            "used for plain text in a font of the theme that has the weight",
        ),
        (Part::UserAreaSeparator | Part::FrameDivider, "display") if idle => APPLIED,
        (Part::MessagesFade, "display") if idle && style.display == Some(Display::None) => APPLIED,
        (Part::ModalBackdrop, "opacity") if idle => APPLIED,
        (
            Part::AlertNote
            | Part::AlertTip
            | Part::AlertImportant
            | Part::AlertWarning
            | Part::AlertCaution,
            _,
        ) => (
            Status::NoCounterpart,
            "the client shows alerts as plain text",
        ),
        (Part::Other, _) if idle && property.ends_with("radius") && style.is_square() => (
            Status::Approximated,
            "a few marks the client draws itself stay round",
        ),
        (Part::ListItem, "list-style" | "list-style-type") if idle => exact(
            style.list_marker != Some(ListMarker::Other),
            "only discs, circles and squares are drawn",
        ),
        (Part::Embed, _)
            if idle && property.starts_with("border") && !property.ends_with("radius") =>
        {
            (
                Status::Approximated,
                "the coloured bar stays beside the line",
            )
        }
        _ => match drawing(part) {
            Some(Drawing::Panel) if idle || states == States::HOVER => {
                if property.starts_with("transition") {
                    transition(style)
                } else {
                    look(property, style)
                }
            }
            Some(Drawing::Control) if property.starts_with("transition") => {
                if is_row(part) {
                    transition(style)
                } else {
                    (Status::Approximated, "the look changes at once")
                }
            }
            Some(Drawing::Control)
                if idle
                    || states == States::HOVER
                    || (part == Part::Input && states == States::FOCUS)
                    || part
                        .own_states()
                        .any(|own| states == own || states == own.union(States::HOVER)) =>
            {
                look(property, style)
            }
            Some(Drawing::Surface) if idle => look(property, style),
            Some(Drawing::Avatar) if idle || part.own_states().any(|own| states == own) => {
                avatar(property, style, idle)
            }
            Some(Drawing::Bare) if idle && is_clear(property, style) => APPLIED,
            _ => NOT_DRAWN,
        },
    }
}

/// What becomes of keeping `part` still.
pub const fn still(part: Part) -> Verdict {
    if drawing(part).is_some() {
        APPLIED
    } else {
        NOT_DRAWN
    }
}

/// Whether `part` plays an animation while it is in `states`.
pub fn moving(part: Part, states: States, pseudo: Option<Pseudo>) -> Verdict {
    let plays = match drawing(part) {
        Some(Drawing::Panel) => states == States::NONE || states == States::HOVER,
        Some(Drawing::Control) if is_row(part) => {
            let mut looks = std::iter::once(States::NONE).chain(part.own_states());
            looks.any(|own| states == own || states == own.union(States::HOVER))
        }
        _ => false,
    };
    if plays && pseudo.is_none() {
        APPLIED
    } else {
        (Status::Unsupported, "animating this part")
    }
}

/// The controls that move between their looks, as panels do.
const fn is_row(part: Part) -> bool {
    matches!(
        part,
        Part::DmItem | Part::ChannelItem | Part::Reaction | Part::ForumPost
    )
}

/// The parts a theme turns to lay the community rail on its side.
const fn holds_communities(part: Part) -> bool {
    matches!(
        part,
        Part::GuildRail | Part::GuildRailScroll | Part::GuildRailContent
    )
}

fn has_image(style: &Style) -> bool {
    !matches!(style.background_image, None | Some(Image::None))
}

fn has_color(style: &Style) -> bool {
    style.background_color.is_some_and(|color| color.a > 0.0)
}

/// Whether `property` takes a background away, from a part that has none here.
fn is_clear(property: &str, style: &Style) -> bool {
    match property {
        "background" => !has_color(style) && !has_image(style),
        "background-color" => !has_color(style),
        "background-image" => !has_image(style),
        _ => false,
    }
}

fn transition(style: &Style) -> Verdict {
    let transition = style.transition.as_ref();
    exact(
        transition.is_none_or(|transition| transition.duration_ms <= 0.0),
        "moves the look of the whole part to :hover and back",
    )
}

/// The background, border, corners, shadow and text colour of a part.
fn look(property: &str, style: &Style) -> Verdict {
    match property {
        "background" | "background-color" | "background-image" => match &style.background_image {
            Some(Image::Linear(linear)) => exact(
                linear.stops.len() <= 8 && linear.angle % 90.0 == 0.0,
                "a slanted gradient is a little shorter, and one has at most eight stops",
            ),
            Some(Image::Url(_)) if property == "background-image" || !has_color(style) => NOT_DRAWN,
            Some(Image::Url(_)) => (Status::Approximated, "only its colour shows"),
            None | Some(Image::None) => APPLIED,
        },
        "color" => (
            Status::Approximated,
            "only text without a colour of its own takes it",
        ),
        "box-shadow" => exact(
            match style.shadow.as_deref() {
                None | Some([]) => true,
                Some([shadow]) => !shadow.inset && shadow.spread == 0.0,
                Some(_) => false,
            },
            "only the first outer shadow shows, without its spread",
        ),
        "backdrop-filter" | "-webkit-backdrop-filter" => APPLIED,
        _ if property.starts_with("border") => {
            if property.ends_with("radius") {
                let corners = style.border_radius.iter().flatten();
                return exact(
                    corners.into_iter().all(|corner| corner.percent == 0.0),
                    "a percentage is of the smaller side",
                );
            }
            let sides = [0, 1, 2, 3].map(|side| style.border(side));
            if sides.iter().all(Option::is_none) {
                return (Status::Approximated, "recolours the client's own line only");
            }
            let solid = !style.border_style.contains(&Some(LineStyle::Other));
            exact(
                solid && sides.iter().all(|side| *side == sides[0]),
                "one solid line goes around the whole part",
            )
        }
        _ => NOT_DRAWN,
    }
}

/// The corners of an avatar and the one line around it: its outline, else its border, else a
/// shadow that is only spread.
fn avatar(property: &str, style: &Style, idle: bool) -> Verdict {
    if property.starts_with("border") && property.ends_with("radius") {
        let first = style.border_radius[0];
        return exact(
            style.border_radius.iter().all(|corner| *corner == first),
            "every corner is as round as the first",
        );
    }
    let bordered = (0..4).any(|side| style.border(side).is_some_and(|(width, _)| width > 0.0));
    let shows = if property.starts_with("outline") {
        true
    } else if property.starts_with("border") {
        style.outline().is_none()
    } else if property == "box-shadow" {
        match style.shadow.as_deref() {
            None | Some([]) => true,
            Some(shadows) => {
                let ring = |shadow: &Shadow| {
                    !shadow.inset
                        && shadow.spread > 0.0
                        && [shadow.x, shadow.y, shadow.blur] == [0.0; 3]
                };
                style.outline().is_none() && !bordered && shadows.iter().any(ring)
            }
        }
    } else {
        false
    };
    if shows {
        exact(idle, "the line takes the place of the presence dot")
    } else {
        NOT_DRAWN
    }
}

/// The picture behind the client and the one over it.
fn picture(pseudo: Pseudo, property: &str, style: &Style) -> Verdict {
    match property {
        "background" | "background-image" => match style.background_image {
            Some(Image::Url(_)) => (
                Status::Approximated,
                "shows a file you choose, or a copy you ask to download",
            ),
            _ if is_clear(property, style) => APPLIED,
            _ => NOT_DRAWN,
        },
        "background-color" if is_clear(property, style) => APPLIED,
        "background-position" | "background-size" | "background-repeat" | "opacity" | "display" => {
            APPLIED
        }
        "content" => {
            let silent = match &style.content {
                Some(Content::Text(text)) => text.is_empty(),
                Some(Content::None) | None => true,
            };
            exact(silent, "the picture shows without the text")
        }
        "filter" => exact(
            style.filter.is_none_or(|filter| filter.blur <= 0.0),
            "the blur is as wide as in a window of 1920 by 1080",
        ),
        "mix-blend-mode" => exact(
            style.blend != Some(Blend::Overlay),
            match pseudo {
                Pseudo::Before => "nothing blends with the ground behind it",
                Pseudo::After => "blended, but too strongly over what is bright",
            },
        ),
        "inset" | "top" | "right" | "bottom" | "left" | "width" | "height" => (
            Status::Approximated,
            "the picture always fills the whole window",
        ),
        _ => NOT_DRAWN,
    }
}

/// The text on a panel.
fn label(property: &str, style: &Style) -> Verdict {
    match property {
        "content" | "color" | "font-size" | "opacity" => APPLIED,
        "font-weight" => (Status::Approximated, "one of four weights is used"),
        "inset" | "top" | "right" | "bottom" | "left" => exact(
            style.inset.into_iter().all(in_pixels),
            "only distances in pixels are used",
        ),
        "background" | "background-color" | "background-image" if is_clear(property, style) => {
            APPLIED
        }
        _ => NOT_DRAWN,
    }
}

/// Whether `size` says nothing or is a number of pixels.
fn in_pixels(size: Option<Size>) -> bool {
    matches!(
        size,
        None | Some(Size::None | Size::Auto | Size::Length(Length { percent: 0.0, .. }))
    )
}

/// The width of the community rail, which `size` gives or limits.
fn rail_width(size: Option<Size>) -> Verdict {
    if in_pixels(size) && size != Some(Size::Auto) {
        (
            Status::Approximated,
            "used while the rail is at a side, and never narrower than an icon",
        )
    } else {
        (Status::NoCounterpart, "only a width in pixels is used")
    }
}

/// The width of a part that fills what holds it, which `size` gives or limits.
fn filling_width(size: Option<Size>) -> Verdict {
    let short = size.and_then(Size::short_of_whole).is_some();
    if short || size == Some(Size::Fill) || in_pixels(size) {
        APPLIED
    } else {
        (
            Status::NoCounterpart,
            "only pixels, or the whole width less some pixels, are used",
        )
    }
}

/// The spaces and sizes of the main screen and of the status on a profile card.
fn space(part: Part, property: &str, style: &Style) -> Option<Verdict> {
    let width = |size| {
        if in_pixels(size) && size != Some(Size::Auto) {
            APPLIED
        } else {
            (Status::NoCounterpart, "only a width in pixels is used")
        }
    };
    let inset = |side: usize| match style.margin[side] {
        Some(Size::Length(Length { px, percent: 0.0 })) if px >= 0.0 => APPLIED,
        _ => (
            Status::NoCounterpart,
            "only a margin in pixels, not below zero, is used",
        ),
    };
    if part == Part::ComposerInput {
        if let Some(sides) = super::style::logical_margin_sides(property) {
            return Some(if sides == [0] {
                (Status::NoCounterpart, "the composer has no top margin")
            } else if sides.contains(&0) {
                (Status::Approximated, "the composer uses only the bottom block margin")
            } else {
                APPLIED
            });
        }
    }
    Some(match (part, property) {
        (
            Part::AppLayout,
            "padding" | "padding-top" | "padding-right" | "padding-bottom" | "padding-left",
        )
        | (
            Part::GuildsLayout | Part::GuildLayoutContent | Part::DmLayout | Part::ThreadSplit,
            "gap" | "column-gap",
        )
        | (Part::ChannelGrid | Part::Chat | Part::FriendsColumn, "gap" | "row-gap")
        | (
            Part::ComposerInput,
            "margin" | "margin-top" | "margin-right" | "margin-bottom" | "margin-left",
        )
        | (Part::MemberList | Part::SearchPanel, "margin-left")
        | (Part::ThreadHeader, "margin-bottom") => APPLIED,
        (Part::GuildsLayout, "flex-direction") => match style.flex_direction {
            Some(Direction::Column | Direction::ColumnReverse) => {
                (Status::Approximated, "the communities stand in a row")
            }
            _ => APPLIED,
        },
        (Part::GuildsLayout, "row-gap") => (
            Status::Approximated,
            "used while the communities stand in a row",
        ),
        (_, "justify-content")
            if holds_communities(part) && style.justify_content != Some(Justify::Other) =>
        {
            (
                Status::Approximated,
                "used while the communities stand in a row",
            )
        }
        (
            Part::ProfileCardInfo
            | Part::ProfileCardPronouns
            | Part::ProfileCardStatus
            | Part::ProfileBio
            | Part::TypingSlot
            | Part::SlowmodeSlot,
            "padding" | "padding-top" | "padding-right" | "padding-bottom" | "padding-left",
        ) => {
            if style.padding.into_iter().all(in_pixels) {
                APPLIED
            } else {
                (Status::Approximated, "only paddings in pixels are used")
            }
        }
        (Part::MemberList | Part::SearchPanel, "margin") => (
            Status::Approximated,
            "only the space before the part is used",
        ),
        (Part::ThreadHeader, "margin") => (
            Status::Approximated,
            "only the space under the part is used",
        ),
        (Part::MemberList | Part::SearchPanel, "width") => width(style.width),
        (Part::MemberList | Part::SearchPanel, "min-width") => width(style.min_width),
        (Part::MemberList | Part::SearchPanel, "max-width") => width(style.max_width),
        (Part::GuildNavbar | Part::DmList, "width" | "min-width" | "max-width") => {
            let size = match property {
                "width" => style.width,
                "min-width" => style.min_width,
                _ => style.max_width,
            };
            match width(size) {
                (Status::Applied, _) => (
                    Status::Approximated,
                    "initial sidebar width within the drag limits, until manually resized",
                ),
                other => other,
            }
        }
        (Part::GuildRail, "width") => rail_width(style.width),
        (Part::GuildRail, "min-width") => rail_width(style.min_width),
        (Part::GuildRail, "max-width") => rail_width(style.max_width),
        (Part::ProfileCardStatus, "width") => filling_width(style.width),
        (Part::ProfileCardStatus, "max-width") => filling_width(style.max_width),
        (Part::ProfileCardStatus, "max-height") if in_pixels(style.max_height) => {
            (Status::Approximated, "the status is one line here")
        }
        (Part::ProfileCardStatus, "margin-right") => inset(1),
        (Part::ProfileCardStatus, "margin-left") => inset(3),
        (Part::ProfileCardStatus, "margin") if inset(1) == APPLIED && inset(3) == APPLIED => (
            Status::Approximated,
            "only the spaces beside the part are used",
        ),
        (Part::UserArea, "width") => (
            Status::Approximated,
            "it only decides whether the part reaches under the community rail",
        ),
        (Part::GuildNavbar | Part::DmList, "height") => (
            Status::Approximated,
            "what it is short of the window is left over the user area",
        ),
        _ => return None,
    })
}
