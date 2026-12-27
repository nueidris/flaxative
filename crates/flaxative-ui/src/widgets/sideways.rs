//! A mouse wheel that scrolls a row ([`sideways`]): content that only scrolls sideways moves
//! with an ordinary wheel too, which turns up and down.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::mouse::{self, ScrollDelta};
use iced::{Event, Length, Rectangle, Size, Vector};

use crate::Element;
use crate::theme::Theme;

/// `content`, for which a turn of the wheel up or down goes to the left or right as well.
pub fn sideways<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    Element::new(Sideways {
        content: content.into(),
    })
}

struct Sideways<'a, M> {
    content: Element<'a, M>,
}

/// `delta` along both axes. Shift swaps them for the content, so the turn stays on both.
fn on_both(delta: ScrollDelta) -> ScrollDelta {
    let along = |x: f32, y: f32| if x == 0.0 { y } else { x };
    match delta {
        ScrollDelta::Lines { x, y } => ScrollDelta::Lines { x: along(x, y), y },
        ScrollDelta::Pixels { x, y } => ScrollDelta::Pixels { x: along(x, y), y },
    }
}

impl<M> Widget<M, Theme, iced::Renderer> for Sideways<'_, M> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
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
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let turned;
        let event = match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                turned = Event::Mouse(mouse::Event::WheelScrolled {
                    delta: on_both(*delta),
                });
                &turned
            }
            event => event,
        };
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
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
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_wheel_turns_to_the_side_and_a_tilted_one_stays() {
        let up = on_both(ScrollDelta::Lines { x: 0.0, y: -2.0 });
        assert_eq!(up, ScrollDelta::Lines { x: -2.0, y: -2.0 });
        let tilted = on_both(ScrollDelta::Pixels { x: 3.0, y: 1.0 });
        assert_eq!(tilted, ScrollDelta::Pixels { x: 3.0, y: 1.0 });
    }
}
