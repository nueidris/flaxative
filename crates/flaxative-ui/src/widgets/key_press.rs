//! A pressable area that the keyboard reaches too: a click or a tap on it, or Enter or
//! Space (not a key repeat, no modifier) while it holds the keyboard focus (Shift+Tab, Tab,
//! `operation::focus`), publishes its message, as a `<button>` of the original does. While it
//! holds the focus it wears the focus ring (`--focus-primary`, [`focus_ring`](super::focus_ring)'s
//! metrics) around its box. Any mouse press or touch anywhere in the window, also one another
//! widget or an overlay takes, ends the focus, so a click never leaves a ring behind.
//!
//! While `keys` is off (a modal or the quick switcher is over it) it is not focusable and
//! takes no key: Enter and Space are the layer's above it. Its focus id starts with
//! [`ID_PREFIX`], so the shell can tell it from a text input ([`is_key_press`]).
//!
//! The rail's group label (collapse and expand, #1576) is one, and so are the buttons of the
//! "Your banner" card (#1567), each around an iced button that still takes the clicks.
//!
//! ```text
//! key_press(content, message, id, radius, keys)
//! ```

use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, key};
use iced::{Border, Color, Event, Length, Rectangle, Size, Vector, mouse, touch};

use super::focus_ring::{RING_INSET, RING_WIDTH};
use crate::Element;
use crate::theme::{Theme, palette};

/// What every [`key_press`] focus id starts with.
pub const ID_PREFIX: &str = "key-press:";

/// The focus id `name` of a [`key_press`].
#[must_use]
pub fn id(name: &str) -> Id {
    Id::from(format!("{ID_PREFIX}{name}"))
}

/// Whether the focusable `id` is a [`key_press`]'s: a button, not a text input.
#[must_use]
pub fn is_key_press(id: &Id) -> bool {
    // `Id` shows its text only through `Debug` (`Id(Custom("…"))`).
    format!("{id:?}").contains(&format!("\"{ID_PREFIX}"))
}

/// `content`, publishing `message` on a click or a tap, or on Enter or Space while focused;
/// `id` (from [`id`]) names it to the focus operations; `radius` is its box's corner, for
/// the ring's; while `keys` is off it is neither focusable nor takes a key.
pub fn key_press<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    message: Message,
    id: Id,
    radius: f32,
    keys: bool,
) -> Element<'a, Message> {
    Element::new(KeyPress {
        content: content.into(),
        message,
        id,
        radius,
        keys,
    })
}

struct KeyPress<'a, Message> {
    content: Element<'a, Message>,
    message: Message,
    id: Id,
    radius: f32,
    keys: bool,
}

/// What the widget keeps between frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct State {
    /// It holds the keyboard focus.
    focused: bool,
    /// The left button went down on it and has not come up yet.
    pressed: bool,
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
    }

    fn unfocus(&mut self) {
        self.focused = false;
    }
}

impl<Message: Clone> Widget<Message, Theme, iced::Renderer> for KeyPress<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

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
        let state = tree.state.downcast_mut::<State>();
        if self.keys {
            operation.focusable(Some(&self.id), layout.bounds(), state);
        } else {
            state.focused = false;
        }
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
        let state = tree.state.downcast_mut::<State>();
        // Any press ends the keyboard focus, whoever takes it (before the captured check).
        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(_))
                | Event::Touch(touch::Event::FingerPressed { .. })
        ) && state.focused
        {
            state.focused = false;
            shell.request_redraw();
        }
        if !self.keys {
            state.focused = false;
        }
        if shell.is_event_captured() {
            if matches!(
                event,
                Event::Mouse(mouse::Event::ButtonReleased(_))
                    | Event::Touch(
                        touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }
                    )
            ) {
                state.pressed = false;
            }
            return;
        }
        let over = cursor.is_over(layout.bounds());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. })
                if over =>
            {
                state.pressed = true;
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. })
                if state.pressed =>
            {
                state.pressed = false;
                if over {
                    shell.publish(self.message.clone());
                    shell.capture_event();
                }
            }
            Event::Touch(touch::Event::FingerLost { .. }) => state.pressed = false,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Enter | key::Named::Space),
                modifiers,
                repeat: false,
                ..
            }) if self.keys && state.focused && modifiers.is_empty() => {
                shell.publish(self.message.clone());
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let inner = self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        );
        if inner == mouse::Interaction::None && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            inner
        }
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
        if tree.state.downcast_ref::<State>().focused {
            let ring = layout.bounds().expand(RING_WIDTH - RING_INSET);
            renderer::Renderer::fill_quad(
                renderer,
                renderer::Quad {
                    bounds: ring,
                    border: Border {
                        color: palette::FOCUS_PRIMARY,
                        width: RING_WIDTH,
                        radius: theme.corner(self.radius + RING_WIDTH - RING_INSET).into(),
                    },
                    ..renderer::Quad::default()
                },
                Color::TRANSPARENT,
            );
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
