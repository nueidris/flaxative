//! A screen under a layer that covers it ([`covered`]): the lightbox (#610), the modals
//! (#646), the context menus and the popouts (#660) are drawn over the main screen, and
//! nothing of it may float over them or take the pointer.

use iced::{Size, Vector, mouse};

use crate::Element;
use crate::theme::Theme;

/// `screen` as an overlay's layer has it while the overlay is closed: alone in a stack.
/// Open, the layer is a stack with the (covered) screen first and the overlay above it; a
/// closed one keeps that shape, so that the overlay opening or closing leaves the screen's
/// widget state alone: a focused text field keeps its focus, a list its scroll (#485, #552).
pub fn alone<'a, M: 'a>(screen: Element<'a, M>) -> Element<'a, M> {
    iced::widget::stack![screen].into()
}

/// `screen` under a layer that covers it (the lightbox, #610; a modal, #646; a context
/// menu or a popout, #660): drawn, with
/// its widget state kept. What floats over the screen (the hover bar of a message,
/// tooltips) is an iced overlay, which a stack draws over every layer, so the covered
/// screen has none; and the pointer is never over it, so nothing under the layer is
/// hovered. Tab does not reach its buttons ([`key_press`](super::key_press)).
pub fn covered<'a, M: 'a>(screen: Element<'a, M>) -> Element<'a, M> {
    Element::new(Covered {
        screen,
        profile_press: None,
        deaf: false,
    })
}

/// [`covered`] for a layer that has the keyboard to itself, as the settings dialog: no key
/// reaches `screen`, Tab does not go into it, and it neither places the input method nor is
/// read for its text. Its fields keep their focus for when the layer closes.
pub fn deafened<'a, M: 'a>(screen: Element<'a, M>) -> Element<'a, M> {
    Element::new(Covered {
        screen,
        profile_press: None,
        deaf: true,
    })
}

type ProfilePress<'a, M> =
    Box<dyn Fn(Option<(fluxer_proto::Snowflake, iced::Rectangle)>) -> M + 'a>;

/// A profile may switch directly to another visible member. Never forward a
/// click to arbitrary buttons, links, or inputs behind the open card.
pub(super) fn under_profile<'a, M: 'a>(
    screen: Element<'a, M>,
    press: ProfilePress<'a, M>,
) -> Element<'a, M> {
    Element::new(Covered {
        screen,
        profile_press: Some(press),
        deaf: false,
    })
}

struct Covered<'a, M> {
    profile_press: Option<ProfilePress<'a, M>>,
    screen: Element<'a, M>,
    /// Whether the keyboard is kept from the screen too ([`deafened`]).
    deaf: bool,
}

/// An operation as a covered screen has it: Tab reaches none of its buttons, and of a
/// [`deafened`] one no field and no text either.
struct Under<'a> {
    operation: &'a mut dyn iced::advanced::widget::Operation,
    deaf: bool,
}

impl iced::advanced::widget::Operation for Under<'_> {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        let deaf = self.deaf;
        self.operation
            .traverse(&mut |operation| operate(&mut Under { operation, deaf }));
    }

    fn container(&mut self, id: Option<&iced::widget::Id>, bounds: iced::Rectangle) {
        self.operation.container(id, bounds);
    }

    fn focusable(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: iced::Rectangle,
        state: &mut dyn iced::advanced::widget::operation::Focusable,
    ) {
        if id.is_some_and(super::key_press::is_key_press) {
            state.unfocus();
        } else if !self.deaf {
            self.operation.focusable(id, bounds, state);
        }
    }

    fn text_input(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: iced::Rectangle,
        state: &mut dyn iced::advanced::widget::operation::TextInput,
    ) {
        if !self.deaf {
            self.operation.text_input(id, bounds, state);
        }
    }

    fn text(&mut self, id: Option<&iced::widget::Id>, bounds: iced::Rectangle, text: &str) {
        if !self.deaf {
            self.operation.text(id, bounds, text);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: iced::Rectangle,
        content_bounds: iced::Rectangle,
        translation: Vector,
        state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.operation
            .scrollable(id, bounds, content_bounds, translation, state);
    }

    fn custom(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: iced::Rectangle,
        state: &mut dyn std::any::Any,
    ) {
        self.operation.custom(id, bounds, state);
    }
}

impl<M> iced::advanced::Widget<M, Theme, iced::Renderer> for Covered<'_, M> {
    // The screen's own tree, so that covering it keeps its widgets' state.
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.screen.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.screen.as_widget().state()
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        self.screen.as_widget().children()
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        self.screen.as_widget().diff(tree);
    }

    fn size(&self) -> Size<iced::Length> {
        self.screen.as_widget().size()
    }

    fn size_hint(&self) -> Size<iced::Length> {
        self.screen.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.screen.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        let mut under = Under {
            operation,
            deaf: self.deaf,
        };
        self.screen
            .as_widget_mut()
            .operate(tree, layout, renderer, &mut under);
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, M>,
        viewport: &iced::Rectangle,
    ) {
        if let Some(press) = &self.profile_press
            && matches!(
                event,
                iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            )
            && let Some(point) = cursor.position_over(layout.bounds())
        {
            let mut hit = super::popout::ProfileHit::new(point);
            self.screen
                .as_widget_mut()
                .operate(tree, layout, renderer, &mut hit);
            shell.publish(press(hit.target));
            shell.capture_event();
            return;
        }
        if self.deaf {
            // Modifiers still arrive, or a field would believe that one is held for ever.
            if matches!(
                event,
                iced::Event::Keyboard(
                    iced::keyboard::Event::KeyPressed { .. }
                        | iced::keyboard::Event::KeyReleased { .. }
                ) | iced::Event::InputMethod(_)
            ) {
                return;
            }
            let mut messages = Vec::new();
            let mut local = iced::advanced::Shell::new(&mut messages);
            self.screen.as_widget_mut().update(
                tree,
                event,
                layout,
                cursor.levitate(),
                renderer,
                clipboard,
                &mut local,
                viewport,
            );
            // A field that kept its focus asks for the input method at every frame.
            *local.input_method_mut() = iced::advanced::InputMethod::Disabled;
            shell.merge(local, |message| message);
            return;
        }
        self.screen.as_widget_mut().update(
            tree,
            event,
            layout,
            cursor.levitate(),
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        self.screen.as_widget().draw(
            tree,
            renderer,
            theme,
            style,
            layout,
            cursor.levitate(),
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        _tree: &iced::advanced::widget::Tree,
        _layout: iced::advanced::Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &iced::Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        mouse::Interaction::None
    }

    fn overlay<'b>(
        &'b mut self,
        _tree: &'b mut iced::advanced::widget::Tree,
        _layout: iced::advanced::Layout<'b>,
        _renderer: &iced::Renderer,
        _viewport: &iced::Rectangle,
        _translation: Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, M, Theme, iced::Renderer>> {
        None
    }
}
