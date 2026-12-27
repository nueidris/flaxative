//! A headless frame of a view for the widget tests: layout, events and drawing through
//! iced's widget protocol with the software renderer, no window and no GPU. Shared by the
//! test binaries that lay views out.
#![allow(dead_code)]
use flaxative_ui::theme::Theme;
use flaxative_ui::theme::fonts::{self, FONT_SANS};
use iced::advanced::renderer::{self, Headless};
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Renderer as _, Shell, clipboard, layout};
use iced::{Color, Event, Pixels, Point, Rectangle, Size, Vector, mouse};

pub const SIZE: Size = Size::new(900.0, 600.0);

pub struct Harness {
    renderer: iced::Renderer,
    /// The window the frames are laid out in: [`SIZE`] unless [`Harness::sized`] says.
    size: Size,
    /// [`Harness::click_each`] checks every this-th point on a new frame (0: none).
    check_every: usize,
}

/// One frame: an element with its widget tree, laid out in a [`SIZE`] window.
pub struct Frame<'a, Message> {
    element: flaxative_ui::Element<'a, Message>,
    tree: Tree,
    node: layout::Node,
}

impl<Message> Frame<'_, Message> {
    /// The laid out element: its node and its children's, in window coordinates.
    pub fn node(&self) -> &layout::Node {
        &self.node
    }

    /// The widget tree as laid out (each widget's state: a text's shaped paragraph).
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// The widget tree, to carry the widgets' state over to the next frame
    /// ([`Harness::frame_after`]).
    pub fn into_tree(self) -> Tree {
        self.tree
    }
}

impl Harness {
    pub fn new() -> Self {
        {
            let mut font_system = iced::advanced::graphics::text::font_system()
                .write()
                .expect("font system");
            for font in fonts::load() {
                font_system.load_font(font);
            }
        }
        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            FONT_SANS,
            Pixels(16.0),
            Some("tiny-skia"),
        ))
        .expect("the software renderer");
        Self {
            renderer,
            size: SIZE,
            check_every: 0,
        }
    }

    /// A harness whose frames are laid out (and receive events) in a window of `size`
    /// (drawing stays [`SIZE`]).
    pub fn sized(size: Size) -> Self {
        Self {
            size,
            ..Self::new()
        }
    }

    /// The window the frames are laid out in.
    pub fn size(&self) -> Size {
        self.size
    }

    pub fn frame<'a, Message>(
        &mut self,
        element: impl Into<flaxative_ui::Element<'a, Message>>,
    ) -> Frame<'a, Message> {
        let mut element = element.into();
        let mut tree = Tree::new(&element);
        let node = element.as_widget_mut().layout(
            &mut tree,
            &self.renderer,
            &layout::Limits::new(Size::ZERO, self.size),
        );
        Frame {
            element,
            tree,
            node,
        }
    }

    /// The next frame of a view whose previous frame left `tree`: the widgets keep their
    /// state, as iced reconciles the tree between frames.
    pub fn frame_after<'a, Message>(
        &mut self,
        element: impl Into<flaxative_ui::Element<'a, Message>>,
        mut tree: Tree,
    ) -> Frame<'a, Message> {
        let mut element = element.into();
        tree.diff(element.as_widget());
        let node = element.as_widget_mut().layout(
            &mut tree,
            &self.renderer,
            &layout::Limits::new(Size::ZERO, self.size),
        );
        Frame {
            element,
            tree,
            node,
        }
    }

    /// What floats over the frame (open tooltips, menus): the texts the overlays show,
    /// each with its bounds in window coordinates, or `None` when nothing floats.
    pub fn overlay<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
    ) -> Option<Vec<(String, Rectangle)>> {
        let mut overlay = frame.element.as_widget_mut().overlay(
            &mut frame.tree,
            Layout::new(&frame.node),
            &self.renderer,
            &Rectangle::with_size(self.size),
            Vector::ZERO,
        )?;
        let node = overlay.as_overlay_mut().layout(&self.renderer, self.size);
        let mut collect = Collect::default();
        overlay
            .as_overlay_mut()
            .operate(Layout::new(&node), &self.renderer, &mut collect);
        Some(collect.placed)
    }

    /// The bounds of every container with the id `id` in what floats over the frame, in
    /// window coordinates and layout order; `None` when nothing floats.
    pub fn overlay_containers<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        id: &'static str,
    ) -> Option<Vec<Rectangle>> {
        let mut overlay = frame.element.as_widget_mut().overlay(
            &mut frame.tree,
            Layout::new(&frame.node),
            &self.renderer,
            &Rectangle::with_size(self.size),
            Vector::ZERO,
        )?;
        let node = overlay.as_overlay_mut().layout(&self.renderer, self.size);
        let mut collect = Collect::default();
        overlay
            .as_overlay_mut()
            .operate(Layout::new(&node), &self.renderer, &mut collect);
        let wanted = iced::widget::Id::new(id);
        Some(
            collect
                .containers
                .into_iter()
                .filter(|(id, _)| *id == wanted)
                .map(|(_, bounds)| bounds)
                .collect(),
        )
    }

    /// Delivers `event` to what floats over the frame (an open dropdown or popover) with
    /// the cursor at `at`, and returns what it published; nothing when nothing floats.
    pub fn overlay_event<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        at: Point,
        event: &Event,
    ) -> Vec<Message> {
        let mut published = Vec::new();
        let Some(mut overlay) = frame.element.as_widget_mut().overlay(
            &mut frame.tree,
            Layout::new(&frame.node),
            &self.renderer,
            &Rectangle::with_size(self.size),
            Vector::ZERO,
        ) else {
            return published;
        };
        let node = overlay.as_overlay_mut().layout(&self.renderer, self.size);
        let mut shell = Shell::new(&mut published);
        overlay.as_overlay_mut().update(
            event,
            Layout::new(&node),
            mouse::Cursor::Available(at),
            &self.renderer,
            &mut clipboard::Null,
            &mut shell,
        );
        drop(shell);
        drop(overlay);
        published
    }

    /// [`Harness::overlay_event`], and whether what floats took the event for itself
    /// (`Shell::capture_event`: the window's own shortcuts, Escape among them, never see it).
    pub fn overlay_event_captured<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        at: Point,
        event: &Event,
    ) -> (Vec<Message>, bool) {
        let mut published = Vec::new();
        let Some(mut overlay) = frame.element.as_widget_mut().overlay(
            &mut frame.tree,
            Layout::new(&frame.node),
            &self.renderer,
            &Rectangle::with_size(self.size),
            Vector::ZERO,
        ) else {
            return (published, false);
        };
        let node = overlay.as_overlay_mut().layout(&self.renderer, self.size);
        let mut shell = Shell::new(&mut published);
        overlay.as_overlay_mut().update(
            event,
            Layout::new(&node),
            mouse::Cursor::Available(at),
            &self.renderer,
            &mut clipboard::Null,
            &mut shell,
        );
        let captured = shell.is_event_captured();
        drop(shell);
        drop(overlay);
        (published, captured)
    }

    /// One frame of what floats over the frame as iced's runtime runs it, the cursor at
    /// `at`: the overlay is asked for and sees the cursor's move and the frame's
    /// `RedrawRequested`, then it is asked for again and drawn (`UserInterface::update`,
    /// then `UserInterface::draw`). Returns the RGBA pixels, as [`Harness::draw`]; `None`
    /// when nothing floats.
    pub fn overlay_frame<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        at: Point,
    ) -> Option<Vec<u8>> {
        let viewport = Rectangle::with_size(self.size);
        let node = {
            let mut overlay = frame.element.as_widget_mut().overlay(
                &mut frame.tree,
                Layout::new(&frame.node),
                &self.renderer,
                &viewport,
                Vector::ZERO,
            )?;
            let node = overlay.as_overlay_mut().layout(&self.renderer, self.size);
            let mut published = Vec::new();
            for event in [
                Event::Mouse(mouse::Event::CursorMoved { position: at }),
                Event::Window(iced::window::Event::RedrawRequested(
                    std::time::Instant::now(),
                )),
            ] {
                let mut shell = Shell::new(&mut published);
                overlay.as_overlay_mut().update(
                    &event,
                    Layout::new(&node),
                    mouse::Cursor::Available(at),
                    &self.renderer,
                    &mut clipboard::Null,
                    &mut shell,
                );
            }
            node
        };
        let overlay = frame.element.as_widget_mut().overlay(
            &mut frame.tree,
            Layout::new(&frame.node),
            &self.renderer,
            &viewport,
            Vector::ZERO,
        )?;
        self.renderer.reset(Rectangle::with_size(SIZE));
        overlay.as_overlay().draw(
            &mut self.renderer,
            &Theme::DARK,
            &renderer::Style {
                text_color: Theme::DARK.colors().text_chat,
            },
            Layout::new(&node),
            mouse::Cursor::Available(at),
        );
        drop(overlay);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the frame size is a small positive integer"
        )]
        let (width, height) = (SIZE.width as u32, SIZE.height as u32);
        Some(
            self.renderer
                .screenshot(Size::new(width, height), 1.0, Color::BLACK),
        )
    }

    /// Delivers `event` with the cursor at `at` and returns what the widgets published.
    pub fn event<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        at: Point,
        event: &Event,
    ) -> Vec<Message> {
        self.event_with_clipboard(frame, at, event, &mut clipboard::Null)
    }

    /// [`Harness::event`] with the widgets reading and writing `clipboard`.
    pub fn event_with_clipboard<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        at: Point,
        event: &Event,
        clipboard: &mut dyn clipboard::Clipboard,
    ) -> Vec<Message> {
        self.event_status_with_clipboard(frame, at, event, clipboard)
            .0
    }

    /// Delivers an event and also returns redraw requested / event captured.
    pub fn event_status<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        at: Point,
        event: &Event,
    ) -> (Vec<Message>, bool, bool) {
        self.event_status_with_clipboard(frame, at, event, &mut clipboard::Null)
    }

    fn event_status_with_clipboard<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        at: Point,
        event: &Event,
        clipboard: &mut dyn clipboard::Clipboard,
    ) -> (Vec<Message>, bool, bool) {
        let mut published = Vec::new();
        let mut shell = Shell::new(&mut published);
        frame.element.as_widget_mut().update(
            &mut frame.tree,
            event,
            Layout::new(&frame.node),
            mouse::Cursor::Available(at),
            &self.renderer,
            clipboard,
            &mut shell,
            &Rectangle::with_size(self.size),
        );
        let redraw = !matches!(shell.redraw_request(), iced::window::RedrawRequest::Wait);
        let captured = shell.is_event_captured();
        (published, redraw, captured)
    }

    /// The pointer's look with the cursor at `at`.
    pub fn interaction<Message>(
        &self,
        frame: &Frame<'_, Message>,
        at: Point,
    ) -> mouse::Interaction {
        frame.element.as_widget().mouse_interaction(
            &frame.tree,
            Layout::new(&frame.node),
            mouse::Cursor::Available(at),
            &Rectangle::with_size(self.size),
            &self.renderer,
        )
    }

    /// A click of `button` at `at`: press, then release.
    pub fn click<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        at: Point,
        button: mouse::Button,
    ) -> Vec<Message> {
        let mut published = self.event(
            frame,
            at,
            &Event::Mouse(mouse::Event::ButtonPressed(button)),
        );
        published.extend(self.event(
            frame,
            at,
            &Event::Mouse(mouse::Event::ButtonReleased(button)),
        ));
        published
    }

    /// Clicks `button` at each of `points` and returns what each click published, in the order
    /// of `points`, each click on a frame of `view` that no other click changed: the same as
    /// building a new frame for every click, without laying the view out (and shaping its
    /// text) again for every point.
    ///
    /// A frame is kept for another point only while the clicks on it leave no trace that the
    /// harness can see: the click published nothing, asked for no redraw and invalidated no
    /// layout or widget (what a widget that changes its own state does, as
    /// `widgets::stateful` does after a press outside it); the cursor was over nothing that
    /// shows an interaction (`None` or `Idle`); and no scrollable moved and no focus changed.
    /// Two clicks on one kept frame are also never closer than 6 px, the distance within which
    /// iced counts a second click as a double click, so a widget that remembers its last click
    /// without reporting it cannot see one. A widget that changes state with none of these
    /// signs would still go unseen: the cross-check below is the safety net.
    ///
    /// Cross-check: with `FLUXER_CLICK_EACH_CHECK=1`, or after [`Harness::check_click_each`],
    /// points are also clicked on a new frame and must publish the same.
    pub fn click_each<'a, Message: std::fmt::Debug>(
        &mut self,
        view: impl Fn() -> flaxative_ui::Element<'a, Message>,
        points: impl IntoIterator<Item = Point>,
        button: mouse::Button,
    ) -> Vec<(Point, Vec<Message>)> {
        /// iced's double-click distance (`mouse::Click`): a click closer than this to the last
        /// one may count as its second.
        const DOUBLE_CLICK: f32 = 6.0;
        let check_every = if std::env::var_os("FLUXER_CLICK_EACH_CHECK").is_some() {
            1
        } else {
            self.check_every
        };
        let mut pending: Vec<(usize, Point)> = points.into_iter().enumerate().collect();
        let mut clicks: Vec<(usize, Point, Vec<Message>)> = Vec::with_capacity(pending.len());
        // Each pass clicks the points that are far enough from every click on the frame it is
        // on; the others wait for a later pass (on a new frame).
        while !pending.is_empty() {
            let mut kept: Option<(Frame<'a, Message>, Vec<Point>)> = None;
            let mut later = Vec::new();
            for (index, at) in pending {
                let (mut frame, mut clicked) = match kept.take() {
                    Some((frame, clicked)) => {
                        if clicked
                            .iter()
                            .any(|earlier| earlier.distance(at) < DOUBLE_CLICK)
                        {
                            later.push((index, at));
                            kept = Some((frame, clicked));
                            continue;
                        }
                        (frame, clicked)
                    }
                    None => (self.frame(view()), Vec::new()),
                };
                let quiet = matches!(
                    self.interaction(&frame, at),
                    mouse::Interaction::None | mouse::Interaction::Idle
                );
                let before = quiet.then(|| self.touched(&mut frame));
                let (published, signalled) = self.traced_click(&mut frame, at, button);
                if check_every > 0 && index % check_every == 0 {
                    let mut fresh = self.frame(view());
                    let expected = self.click(&mut fresh, at, button);
                    assert_eq!(
                        format!("{published:?}"),
                        format!("{expected:?}"),
                        "click_each at {at:?}: a kept frame published other messages than a new one"
                    );
                }
                if published.is_empty()
                    && !signalled
                    && before.is_some_and(|before| before == self.touched(&mut frame))
                {
                    clicked.push(at);
                    kept = Some((frame, clicked));
                }
                clicks.push((index, at, published));
            }
            pending = later;
        }
        clicks.sort_by_key(|(index, _, _)| *index);
        clicks
            .into_iter()
            .map(|(_, at, published)| (at, published))
            .collect()
    }

    /// Makes [`Harness::click_each`] click every `every`-th point on a new frame too and
    /// assert the same messages (`1`: every point; `0`: none).
    pub fn check_click_each(&mut self, every: usize) {
        self.check_every = every;
    }

    /// [`Harness::click`], and whether either event asked for a redraw or invalidated the
    /// layout or the widgets.
    fn traced_click<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        at: Point,
        button: mouse::Button,
    ) -> (Vec<Message>, bool) {
        let mut published = Vec::new();
        let mut signalled = false;
        for event in [
            mouse::Event::ButtonPressed(button),
            mouse::Event::ButtonReleased(button),
        ] {
            let mut shell = Shell::new(&mut published);
            frame.element.as_widget_mut().update(
                &mut frame.tree,
                &Event::Mouse(event),
                Layout::new(&frame.node),
                mouse::Cursor::Available(at),
                &self.renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(self.size),
            );
            signalled |= shell.is_layout_invalid()
                || shell.are_widgets_invalid()
                || !matches!(shell.redraw_request(), iced::window::RedrawRequest::Wait);
        }
        (published, signalled)
    }

    /// The state a click could leave behind unseen: each scrollable's offset, each focusable
    /// widget's focus.
    fn touched<Message>(&mut self, frame: &mut Frame<'_, Message>) -> Touched {
        let mut touched = Touched::default();
        frame.element.as_widget_mut().operate(
            &mut frame.tree,
            Layout::new(&frame.node),
            &self.renderer,
            &mut touched,
        );
        touched
    }

    /// The text of every `text` widget of the frame, in layout order.
    pub fn texts<Message>(&mut self, frame: &mut Frame<'_, Message>) -> Vec<String> {
        let mut collect = Collect::default();
        self.operate(frame, &mut collect);
        collect.texts
    }

    /// The text of every `text` widget of the frame with its bounds in window coordinates,
    /// in layout order.
    pub fn placed<Message>(&mut self, frame: &mut Frame<'_, Message>) -> Vec<(String, Rectangle)> {
        let mut collect = Collect::default();
        self.operate(frame, &mut collect);
        collect.placed
    }

    /// Every text widget of the frame with its bounds, in window coordinates (an alias of
    /// [`Self::placed`]).
    pub fn placed_texts<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
    ) -> Vec<(String, Rectangle)> {
        self.placed(frame)
    }

    /// The cards of the open context menu (`context_menu::CARD_ID`), main card first, in
    /// window coordinates.
    pub fn menu_cards<Message>(&mut self, frame: &mut Frame<'_, Message>) -> Vec<Rectangle> {
        let mut collect = Collect::default();
        self.operate(frame, &mut collect);
        let card = iced::widget::Id::new(flaxative_ui::widgets::context_menu::CARD_ID);
        collect
            .containers
            .into_iter()
            .filter(|(id, _)| *id == card)
            .map(|(_, bounds)| bounds)
            .collect()
    }

    /// The bounds of every container of the frame with the id `id`, in window coordinates
    /// and layout order.
    pub fn containers<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        id: &'static str,
    ) -> Vec<Rectangle> {
        let mut collect = Collect::default();
        self.operate(frame, &mut collect);
        let wanted = iced::widget::Id::new(id);
        collect
            .containers
            .into_iter()
            .filter(|(id, _)| *id == wanted)
            .map(|(_, bounds)| bounds)
            .collect()
    }

    /// Whether the frame has a focusable widget (a text box) with the id `id`.
    pub fn has_focusable<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        id: &'static str,
    ) -> bool {
        let mut collect = Collect::default();
        self.operate(frame, &mut collect);
        let wanted = iced::widget::Id::new(id);
        collect.focusables.contains(&wanted)
    }

    /// Runs `operation` over the frame's widgets, as the runtime runs a widget task, and
    /// returns what it finds.
    pub fn run<Message, T>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        mut operation: impl iced::advanced::widget::Operation<T>,
    ) -> Option<T> {
        frame.element.as_widget_mut().operate(
            &mut frame.tree,
            Layout::new(&frame.node),
            &self.renderer,
            &mut iced::advanced::widget::operation::black_box(&mut operation),
        );
        match operation.finish() {
            iced::advanced::widget::operation::Outcome::Some(found) => Some(found),
            _ => None,
        }
    }

    /// Runs `operation` over the frame's widgets (a scroll, a read of their state).
    pub fn operate_with<Message>(
        &mut self,
        frame: &mut Frame<'_, Message>,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        frame.element.as_widget_mut().operate(
            &mut frame.tree,
            Layout::new(&frame.node),
            &self.renderer,
            operation,
        );
    }

    fn operate<Message>(&mut self, frame: &mut Frame<'_, Message>, operation: &mut Collect) {
        frame.element.as_widget_mut().operate(
            &mut frame.tree,
            Layout::new(&frame.node),
            &self.renderer,
            operation,
        );
    }

    /// Draws the frame with the cursor at `cursor` and returns its RGBA pixels, row by
    /// row; with `FLUXER_UI_DUMP_DIR` set, also writes them there as `name`.png.
    pub fn draw<Message>(
        &mut self,
        frame: &Frame<'_, Message>,
        cursor: Point,
        name: &str,
    ) -> Vec<u8> {
        self.draw_scaled(frame, cursor, name, 1.0)
    }

    /// [`Harness::draw`] in a window of scale factor `scale`: the frame is `SIZE` times
    /// `scale` physical pixels wide and high ([`pixel_scaled`] reads it).
    pub fn draw_scaled<Message>(
        &mut self,
        frame: &Frame<'_, Message>,
        cursor: Point,
        name: &str,
        scale: f32,
    ) -> Vec<u8> {
        let viewport = Rectangle::with_size(SIZE);
        self.renderer.reset(viewport);
        frame.element.as_widget().draw(
            &frame.tree,
            &mut self.renderer,
            &Theme::DARK,
            &renderer::Style {
                text_color: Theme::DARK.colors().text_chat,
            },
            Layout::new(&frame.node),
            mouse::Cursor::Available(cursor),
            &viewport,
        );
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the frame size is a small positive integer"
        )]
        let (width, height) = (
            (SIZE.width * scale).round() as u32,
            (SIZE.height * scale).round() as u32,
        );
        let pixels = self
            .renderer
            .screenshot(Size::new(width, height), scale, Color::BLACK);
        assert_eq!(pixels.len(), (width * height * 4) as usize);
        if let Some(dir) = std::env::var_os("FLUXER_UI_DUMP_DIR") {
            let path = std::path::Path::new(&dir).join(format!("{name}.png"));
            image::RgbaImage::from_raw(width, height, pixels.clone())
                .expect("a frame of pixels")
                .save(path)
                .expect("write the frame");
        }
        pixels
    }
}

/// The pixel at physical `(x, y)` of what [`Harness::draw_scaled`] returned at `scale`.
#[allow(dead_code, reason = "not every test binary draws at a scale")]
pub fn pixel_scaled(pixels: &[u8], scale: f32, x: usize, y: usize) -> [u8; 4] {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the frame size is a small positive integer"
    )]
    let width = (SIZE.width * scale).round() as usize;
    let at = (y * width + x) * 4;
    [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
}

/// The pixel at `(x, y)` of what [`Harness::draw`] returned.
pub fn pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the frame size is a small positive integer"
    )]
    let start = (y * SIZE.width as usize + x) * 4;
    [
        pixels[start],
        pixels[start + 1],
        pixels[start + 2],
        pixels[start + 3],
    ]
}

/// Collects the texts and the focusable widgets' ids of a frame.
#[derive(Default)]
struct Collect {
    texts: Vec<String>,
    /// The texts with their bounds.
    placed: Vec<(String, Rectangle)>,
    /// The containers that have an id, with their bounds.
    containers: Vec<(iced::widget::Id, Rectangle)>,
    focusables: Vec<iced::widget::Id>,
}

impl iced::advanced::widget::Operation for Collect {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&iced::widget::Id>, bounds: Rectangle) {
        if let Some(id) = id {
            self.containers.push((id.clone(), bounds));
        }
    }

    fn text(&mut self, _id: Option<&iced::widget::Id>, bounds: Rectangle, text: &str) {
        self.texts.push(text.to_owned());
        self.placed.push((text.to_owned(), bounds));
    }

    fn focusable(
        &mut self,
        id: Option<&iced::widget::Id>,
        _bounds: Rectangle,
        _state: &mut dyn iced::advanced::widget::operation::Focusable,
    ) {
        if let Some(id) = id {
            self.focusables.push(id.clone());
        }
    }
}

/// Each scrollable's bounds and offset and each focusable widget's bounds and focus, in
/// layout order ([`Harness::click_each`]).
#[derive(Default, PartialEq)]
struct Touched {
    scrollables: Vec<(Rectangle, Vector)>,
    focusables: Vec<(Rectangle, bool)>,
}

impl iced::advanced::widget::Operation for Touched {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        _id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.scrollables.push((bounds, translation));
    }

    fn focusable(
        &mut self,
        _id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        state: &mut dyn iced::advanced::widget::operation::Focusable,
    ) {
        self.focusables.push((bounds, state.is_focused()));
    }
}

/// The points of a grid over `x` and `y`, row by row.
pub fn grid(
    x: impl Iterator<Item = u16> + Clone,
    y: impl Iterator<Item = u16>,
) -> impl Iterator<Item = Point> {
    y.flat_map(move |y| {
        x.clone()
            .map(move |x| Point::new(f32::from(x), f32::from(y)))
    })
}

/// One frame of a menu under a resting cursor ([`hover_frames`]).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuFrame {
    /// The cards, main card first, in window coordinates.
    pub cards: Vec<Rectangle>,
    /// The submenu that was open when the frame was built.
    pub open: Option<usize>,
}

/// A menu with the cursor resting at `cursor` for `frames` frames, as iced runs it: each
/// frame rebuilds the view for the submenu that is open (`view`), keeps the widget tree,
/// lays it out and delivers an event (the cursor's move on the first frame, a redraw
/// after), and the submenu messages it publishes (`submenu_of`) decide the next frame's
/// open submenu. Starts with `open` and from the tree `tree` when given.
pub fn hover_frames<'a, Message>(
    harness: &mut Harness,
    view: impl Fn(Option<usize>) -> flaxative_ui::Element<'a, Message>,
    submenu_of: impl Fn(&Message) -> Option<Option<usize>>,
    mut open: Option<usize>,
    path: &[Point],
    frames: usize,
) -> Vec<MenuFrame> {
    let mut tree: Option<Tree> = None;
    let mut seen = Vec::new();
    let points = path.len().max(1);
    for index in 0..frames.max(points) {
        let mut frame = match tree.take() {
            Some(tree) => harness.frame_after(view(open), tree),
            None => harness.frame(view(open)),
        };
        seen.push(MenuFrame {
            cards: harness.menu_cards(&mut frame),
            open,
        });
        let at = path[index.min(points - 1)];
        let event = if index < points {
            Event::Mouse(mouse::Event::CursorMoved { position: at })
        } else {
            Event::Window(iced::window::Event::RedrawRequested(
                std::time::Instant::now(),
            ))
        };
        for message in harness.event(&mut frame, at, &event) {
            if let Some(next) = submenu_of(&message) {
                open = next;
            }
        }
        tree = Some(frame.into_tree());
    }
    seen
}
