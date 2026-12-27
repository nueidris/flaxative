//! The green ring around the avatar of somebody who is speaking
//! (`fork:fluxer_app/src/features/ui/avatars/AvatarWithPresence.module.css`,
//! `.containerSpeaking`).
//!
//! The web app draws it as a CSS outline: outside the avatar, without taking room in the
//! layout. [`speaking_ring`] does the same: the element it returns has the size of its
//! content, and the ring is painted around it, over whatever is next to the avatar.
//!
//! ```text
//! speaking_ring(avatar::view(source, 24.0, None), 24.0, row.speaking)
//! ```

use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::{Border, Color, Event, Length, Rectangle, Size, Vector, mouse};

use super::avatar;
use crate::Element;
use crate::theme::skin::Ring;
use crate::theme::{Theme, palette, view_theme};

/// `outline-color: #22c55e`. The fork writes this colour out; it is not a theme token.
pub const COLOR: Color = palette::GREEN_500;
/// `outline-width: min(0.1875rem, 10cqi)`: the widest the ring gets.
const MAX_WIDTH: f32 = 3.0;
/// `10cqi`: a tenth of the avatar's width.
const WIDTH_RATIO: f32 = 0.1;

/// How wide the ring around an avatar of `size` logical pixels is.
#[must_use]
pub fn ring_width(size: f32) -> f32 {
    if size.is_finite() {
        (size * WIDTH_RATIO).clamp(0.0, MAX_WIDTH)
    } else {
        0.0
    }
}

/// `content` (an avatar of `size` logical pixels) with the speaking ring around it
/// while `speaking`. The ring takes no room: leave [`ring_width`] free around the avatar.
pub fn speaking_ring<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    size: f32,
    speaking: bool,
) -> Element<'a, Message> {
    let ring = speaking.then(|| Ring {
        width: ring_width(size),
        gap: 0.0,
        color: COLOR,
    });
    ringed(content, avatar::corner(&view_theme(), size), ring)
}

/// `content`, whose corners have the radius `corner`, with `ring` drawn over it. The ring
/// takes no room.
pub fn ringed<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    corner: f32,
    ring: Option<Ring>,
) -> Element<'a, Message> {
    Element::new(Ringed {
        content: content.into(),
        corner,
        ring: ring.filter(|ring| ring.width > 0.0),
    })
}

/// Draws its content, then the ring around the content's bounds.
struct Ringed<'a, Message> {
    content: Element<'a, Message>,
    corner: f32,
    ring: Option<Ring>,
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Ringed<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let Some(ring) = self.ring else {
            return;
        };
        let out = ring.gap + ring.width;
        let bounds = layout.bounds().expand(out);
        let quad = renderer::Quad {
            bounds,
            border: Border {
                color: ring.color,
                width: ring.width,
                // As CSS has it: a square corner stays square however far out the line is.
                radius: if self.corner > 0.0 {
                    (self.corner + out).max(0.0).into()
                } else {
                    0.0.into()
                },
            },
            // The ring is thinner than a pixel is exact: 2.4 px on a 24 px avatar.
            snap: false,
            ..renderer::Quad::default()
        };
        if ring.gap < 0.0 {
            // A layer draws its pictures over its quads, and this line is over the picture.
            renderer::Renderer::with_layer(renderer, bounds, |renderer| {
                renderer::Renderer::fill_quad(renderer, quad, Color::TRANSPARENT);
            });
        } else {
            renderer::Renderer::fill_quad(renderer, quad, Color::TRANSPARENT);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_is_a_tenth_of_the_avatar_up_to_three_pixels() {
        assert!((ring_width(24.0) - 2.4).abs() < 1e-6);
        assert!((ring_width(28.0) - 2.8).abs() < 1e-6);
        assert!((ring_width(30.0) - 3.0).abs() < 1e-6);
        assert!((ring_width(80.0) - 3.0).abs() < 1e-6);
        // Nonsense sizes give no ring instead of a panic.
        assert!(ring_width(0.0).abs() < 1e-6);
        assert!(ring_width(-8.0).abs() < 1e-6);
        assert!(ring_width(f32::NAN).abs() < 1e-6);
        assert!(ring_width(f32::INFINITY).abs() < 1e-6);
    }
}
