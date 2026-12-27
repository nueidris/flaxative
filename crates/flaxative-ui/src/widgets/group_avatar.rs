//! The picture of a group DM without an icon: its members' avatars in a cluster (#207,
//! `fork:fluxer_app/src/features/app/components/shared/GroupDMAvatar.tsx:228-473`).
//!
//! ```text
//!  two members               three members
//!  +---------+               +---------+
//!  |(A)      |  A: 0.70×     |(A)   (B)|  0.68× each, the cluster at most 32 px
//!  |    (B)  |  B over A     |   (C)   |  each later avatar cut out of the earlier ones
//!  +---------+               +---------+
//! ```
//!
//! A group with one other member shows that member and the user. Each later avatar is cut
//! out of the earlier ones by a circle 2 px wider than itself. The original cuts with SVG
//! masks; here the cut-out is painted in the colour of the surface behind the cluster, as
//! [`avatar::view_on`] does for the presence dot's surround. The group's status dot sits
//! where an avatar of the cluster's size has its own.

use fluxer_proto::UserStatus;
use iced::advanced::image::{self as advanced_image, Renderer as _};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Widget, layout};
use iced::{Border, Color, Element as IcedElement, Length, Rectangle, Size, border, mouse};

use super::avatar::{self, Source, status_color, status_geometry};
use super::round_image;
use crate::theme::Theme;

/// `getAvatarPosition`: the avatars of a two-member cluster are 0.70 of its edge.
pub const TWO_RATIO: f32 = 0.70;
/// Those of a three-member cluster are 0.68 of it.
pub const THREE_RATIO: f32 = 0.68;
/// `avatarBorderSize`: how much wider than an avatar the circle cut out of the earlier ones
/// is.
pub const CUTOUT: f32 = 2.0;
/// `clusterSize = count === 3 ? Math.min(size, 32) : size`.
pub const THREE_MAX: f32 = 32.0;

/// Where one avatar of a cluster sits, in logical pixels from the cluster's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub left: f32,
    pub top: f32,
    /// The avatar's edge.
    pub size: f32,
}

impl Slot {
    /// The avatar's bounds inside a cluster at `origin`.
    fn bounds(self, origin: iced::Point) -> Rectangle {
        Rectangle {
            x: origin.x + self.left,
            y: origin.y + self.top,
            width: self.size,
            height: self.size,
        }
    }
}

/// The edge of the cluster of `count` avatars drawn at `size`: a three-member cluster is at
/// most [`THREE_MAX`].
#[must_use]
pub fn cluster_size(count: usize, size: f32) -> f32 {
    if count == 3 {
        size.min(THREE_MAX)
    } else {
        size
    }
}

/// `getAvatarPosition(count, index, size)` for every index: where the `count` avatars of a
/// cluster of edge `size` (see [`cluster_size`]) go. One avatar (or more than three) fills
/// the cluster; extra avatars beyond three are not drawn.
#[must_use]
pub fn slots(count: usize, size: f32) -> Vec<Slot> {
    match count {
        0 => Vec::new(),
        2 => {
            let avatar = size * TWO_RATIO;
            let inset = (size * 0.06).min(avatar * 0.18);
            vec![
                Slot {
                    left: 0.0,
                    top: inset,
                    size: avatar,
                },
                Slot {
                    left: size - avatar,
                    top: size - avatar - inset,
                    size: avatar,
                },
            ]
        }
        3 => {
            let avatar = size * THREE_RATIO;
            let inset = (size * 0.04).min(avatar * 0.12);
            let bottom = size - avatar - inset;
            vec![
                Slot {
                    left: 0.0,
                    top: inset,
                    size: avatar,
                },
                Slot {
                    left: size - avatar,
                    top: inset,
                    size: avatar,
                },
                Slot {
                    left: (size - avatar) / 2.0,
                    top: bottom,
                    size: avatar,
                },
            ]
        }
        _ => vec![Slot {
            left: 0.0,
            top: 0.0,
            size,
        }],
    }
}

/// The cluster of `faces` (at most three are drawn) at `size` (see [`cluster_size`]) on a
/// surface of colour `backdrop`, with the group's presence dot when `status` is given.
pub fn view<'a, Message: 'a>(
    faces: Vec<Source>,
    size: f32,
    status: Option<UserStatus>,
    backdrop: Color,
) -> IcedElement<'a, Message, Theme, iced::Renderer> {
    view_typing(faces, size, status, backdrop, false)
}

/// [`view`] with the group's status dot turned into the typing pill while `typing` and the
/// group has a status (`GroupDMAvatar`'s `shouldShowTypingIndicator`, #383).
pub fn view_typing<'a, Message: 'a>(
    faces: Vec<Source>,
    size: f32,
    status: Option<UserStatus>,
    backdrop: Color,
    typing: bool,
) -> IcedElement<'a, Message, Theme, iced::Renderer> {
    let mut faces = faces;
    faces.truncate(3);
    let size = if size.is_finite() { size.max(0.0) } else { 0.0 };
    IcedElement::new(GroupAvatar {
        size: cluster_size(faces.len(), size),
        image_scale: round_image::view_scale(),
        faces,
        status,
        backdrop,
        typing,
    })
}

/// See [`view`].
struct GroupAvatar {
    faces: Vec<Source>,
    size: f32,
    image_scale: f32,
    status: Option<UserStatus>,
    backdrop: Color,
    typing: bool,
}

/// `bounds` as a tile with corners of radius `corner`.
fn tile(bounds: Rectangle, corner: f32) -> Quad {
    Quad {
        bounds,
        border: border::rounded(corner),
        ..Quad::default()
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for GroupAvatar {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.resolve(
            Length::Fixed(self.size),
            Length::Fixed(self.size),
            Size::new(self.size, self.size),
        ))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.intersection(viewport).is_none() {
            return;
        }
        let origin = bounds.position();
        let slots = slots(self.faces.len(), self.size);
        // Each avatar in its own layer: a layer draws its quads under its images, and each
        // cut-out has to cover the avatars before it.
        for (index, (face, slot)) in self.faces.iter().zip(&slots).enumerate() {
            let face_bounds = slot.bounds(origin);
            let corner = avatar::corner(theme, slot.size);
            let clip = face_bounds.expand(CUTOUT);
            renderer.with_layer(clip, |renderer| {
                if index > 0 {
                    let around = if corner > 0.0 { corner + CUTOUT } else { 0.0 };
                    renderer.fill_quad(tile(clip, around), self.backdrop);
                }
                let handle = match face {
                    Source::Image(handle) => Some(round_image::prefiltered(
                        handle,
                        slot.size,
                        self.image_scale,
                    )),
                    Source::AnimatedImage(handle) => Some(handle.clone()),
                    Source::Default(index) => Some(round_image::prefiltered(
                        &avatar::default_avatar(*index),
                        slot.size,
                        self.image_scale,
                    )),
                    Source::Placeholder => None,
                };
                match handle {
                    Some(handle) => {
                        // The software renderer ignores the radius: a masked picture (#1065).
                        let share = round_image::share(corner, slot.size);
                        let handle = round_image::for_renderer(renderer, &handle, share);
                        let mut image = advanced_image::Image::new(handle);
                        image.border_radius = corner.into();
                        renderer.draw_image(image, face_bounds, face_bounds);
                    }
                    None => renderer.fill_quad(
                        tile(face_bounds, corner),
                        theme.colors().background_secondary_alt,
                    ),
                }
            });
        }
        // `supportsStatus`: no dot on a cluster of 16 px or less.
        if let Some(status) = self.status.as_ref().filter(|_| self.size > 16.0) {
            if self.typing {
                avatar::draw_typing(
                    renderer,
                    origin,
                    self.size,
                    status_color(status),
                    self.backdrop,
                );
                return;
            }
            let geometry = status_geometry(self.size);
            let at = |diameter: f32| Quad {
                bounds: Rectangle {
                    x: origin.x + geometry.cx - diameter / 2.0,
                    y: origin.y + geometry.cy - diameter / 2.0,
                    width: diameter,
                    height: diameter,
                },
                border: Border::default().rounded(diameter / 2.0),
                ..Quad::default()
            };
            renderer.with_layer(bounds.expand(geometry.radius), |renderer| {
                renderer.fill_quad(at(geometry.radius * 2.0), self.backdrop);
            });
            renderer.with_layer(bounds.expand(geometry.radius), |renderer| {
                renderer.fill_quad(at(geometry.size), status_color(status));
            });
            if let Some((cut, radius)) = avatar::status_mark_cutout(status, geometry.size) {
                let base = at(geometry.size).bounds;
                renderer.with_layer(bounds.expand(geometry.radius), |renderer| {
                    renderer.fill_quad(Quad {
                        bounds: Rectangle { x: base.x + cut.x, y: base.y + cut.y, ..cut },
                        border: border::rounded(radius),
                        ..Quad::default()
                    }, self.backdrop);
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_member_clusters_are_at_most_32_px() {
        assert!((cluster_size(3, 80.0) - 32.0).abs() < f32::EPSILON);
        assert!((cluster_size(2, 80.0) - 80.0).abs() < f32::EPSILON);
    }

    #[test]
    fn one_or_four_faces_fill_the_cluster() {
        assert_eq!(
            slots(1, 32.0),
            vec![Slot {
                left: 0.0,
                top: 0.0,
                size: 32.0
            }]
        );
        assert!(slots(0, 32.0).is_empty());
    }
}
