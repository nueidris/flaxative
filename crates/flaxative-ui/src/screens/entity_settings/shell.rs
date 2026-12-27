//! The full-screen layout of the community and channel settings
//! (`DLG/shared/DesktopEntitySettingsView.tsx`, `DLG/shared/SettingsModalLayout.module.css`,
//! `feat/guild/components/modals/GuildSettingsModal.module.css`): the same shape as the user
//! settings, whose navigation pieces it reuses ([`crate::screens::settings::nav`]).
//!
//! ```text
//! +----------------+------------------------------------------+
//! | entity name    | tab title                            [x] |  or the unsaved-changes bar
//! |                +------------------------------------------+
//! | rows           |                                          |
//! | HEADING        |   page (740 wide at most, centred)       |
//! | rows           |                                          |
//! | danger row     |                                          |
//! +----------------+------------------------------------------+
//! ```
//!
//! Everything is a plain UI model: the caller fills [`ShellModel`] and the optional
//! [`BarModel`] from its core models, gives each row the message it sends, and decides what
//! [`Message::Close`] (the close button, or Escape anywhere on the screen that no widget
//! took), [`Message::Reset`] and [`Message::Save`] do. Blocking a change of tab while the
//! form is dirty is the caller's too: it keeps the tab and bumps [`BarModel::flash`].

use flaxative_core::theme_css::Part;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, key};
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, column, container, row, scrollable, svg, text};
use iced::{
    Center, Element as IcedElement, Event, Fill, Length, Padding, Pixels, Rectangle, Size, Vector,
    mouse,
};

use super::bar::{self, BarModel};
use crate::Element;
use crate::screens::settings::nav::{self, RowLook};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::theme::{Theme, palette};

/// `.desktopHeader { height: 3.75rem }` (its 1 px `border-bottom` included).
pub(crate) const HEADER_HEIGHT: f32 = 60.0;
/// `.desktopHeader { padding: 0 1rem }`.
pub(crate) const HEADER_PADDING_X: f32 = 16.0;
/// `.title { font-weight: 600; font-size: 1.125rem; line-height: 1.5rem }`.
const TITLE_SIZE: f32 = 18.0;
const TITLE_LINE_HEIGHT: f32 = 24.0;
/// `.titleWrapper { margin-inline-end: 1rem }`.
const TITLE_GAP: f32 = 16.0;
/// The close button (as the user settings') and its `XIcon` (`.icon { height: 1rem }`).
const CLOSE_BUTTON: f32 = 32.0;
const CLOSE_GLYPH: f32 = 16.0;
/// `.desktopScrollInner { max-width: clamp(46.25rem, 85%, 60rem) }`: the lower bound.
const CONTENT_MAX_WIDTH: f32 = 740.0;
/// `--settings-edge-gutter`, as the user settings draw it.
const CONTENT_GUTTER: f32 = 32.0;
/// `.guildName { font-weight: 500; font-size: 1.067rem }`.
const NAME_SIZE: f32 = 17.0;
/// `.sidebarHeader { padding: 0.375rem 0.25rem 0.375rem 0.625rem; margin-bottom: 1.5rem }`.
const NAME_PADDING: Padding = Padding {
    top: 6.0,
    right: 4.0,
    bottom: 6.0,
    left: 10.0,
};
const NAME_MARGIN: f32 = 24.0;

/// What the shell itself emits; the caller's rows send their own messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// The bar's "Reset".
    Reset,
    /// The bar's "Save changes".
    Save,
    /// The close button, or Escape. The caller decides whether the settings close (they do
    /// not while the open tab is dirty: it flashes the bar instead).
    Close,
}

/// A row of the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavItem<M> {
    pub label: String,
    /// The tab's icon (`EntitySettingsTab.icon`), before the label.
    pub icon: Option<IconName>,
    /// The open tab.
    pub selected: bool,
    /// A row that leaves the settings (the community's "Members"): the arrow-out icon after
    /// its label.
    pub external: bool,
    /// What a click sends.
    pub on_press: M,
}

/// A group of rows under its heading; the first group of the community settings has none
/// (`hiddenCategory`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavGroup<M> {
    pub label: Option<String>,
    pub items: Vec<NavItem<M>>,
}

/// What the shell shows around the open tab's page.
pub struct ShellModel<'a, M> {
    /// The header's title: the open tab's name (`settingsTitle`).
    pub title: String,
    /// The name at the top of the sidebar: the community's or the channel's
    /// (`sidebarTitle`).
    pub sidebar_title: String,
    /// The sidebar's groups, in order.
    pub nav: Vec<NavGroup<M>>,
    /// The destructive row after the groups ("Delete community", "Delete channel").
    pub danger: Option<NavItem<M>>,
    /// Drawn instead of the groups and the danger row (`SettingsSidebar.overrideContent`:
    /// the Roles tab's own list of roles). It fills the sidebar under its title and scrolls
    /// itself, with `settings::nav::LIST_PADDING` around its rows inside its scrollable
    /// (`settings::nav::panel_self_scrolled`).
    pub sidebar_override: Option<Element<'a, M>>,
}

/// The settings screen: the sidebar, then the header (or `bar` in its place) over `page`.
pub fn view<'a, M: Clone + From<Message> + 'a>(
    model: ShellModel<'a, M>,
    page: Element<'a, M>,
    bar: Option<BarModel>,
    reduced_motion: bool,
) -> Element<'a, M> {
    let ShellModel {
        title,
        sidebar_title,
        nav: groups,
        danger,
        sidebar_override,
    } = model;
    let sidebar = match sidebar_override {
        // It scrolls itself, so that a drag in it can scroll it.
        Some(custom) => nav::panel_self_scrolled(name(sidebar_title), custom),
        None => {
            let mut list = Column::new();
            for group in groups {
                list = list.push(nav::group(
                    group.label.as_deref(),
                    group.items.into_iter().map(|item| nav_row(item, false)),
                ));
            }
            let list = list.push(danger.map(|item| nav_row(item, true))).into();
            nav::panel(Some(name(sidebar_title)), list, None)
        }
    };

    let header = bar::header(header(title), bar, reduced_motion);
    let content = container(container(page).max_width(CONTENT_MAX_WIDTH).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            left: CONTENT_GUTTER,
            right: CONTENT_GUTTER,
            ..Padding::ZERO
        });
    let main = container(column![
        header,
        crate::screens::settings::border(),
        scrollable(content).width(Fill).height(Fill),
    ])
    .width(Fill)
    .height(Fill)
    // `.desktopContent { background: var(--background-secondary) }`, `--background-primary`
    // in the light theme.
    .style(surface(
        Part::SettingsContent,
        palette::container::settings_content,
    ));
    OnEscape {
        content: row![sidebar, main].into(),
        on_escape: M::from(Message::Close),
    }
    .into()
}

fn nav_row<'a, M: Clone + 'a>(item: NavItem<M>, danger: bool) -> Element<'a, M> {
    nav::row(
        &item.label,
        item.icon,
        RowLook {
            selected: item.selected,
            danger,
            external: item.external,
        },
        item.on_press,
    )
}

/// `.sidebarHeader`: the entity's name, on one line.
fn name<'a, M: 'a>(label: String) -> Element<'a, M> {
    container(
        container(
            text(label)
                .size(NAME_SIZE)
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
                .width(Fill),
        )
        .padding(NAME_PADDING)
        .clip(true),
    )
    .padding(Padding {
        bottom: NAME_MARGIN,
        ..Padding::ZERO
    })
    .into()
}

/// `.desktopHeader` with `.titleContent`: the tab's name on the left, the close button on
/// the right.
fn header<'a, M: Clone + From<Message> + 'a>(title: String) -> Element<'a, M> {
    let close = button(
        container(
            svg(icons::svg(IconName::X))
                .width(CLOSE_GLYPH)
                .height(CLOSE_GLYPH)
                .style(palette::svg::icon),
        )
        .center(Fill),
    )
    .width(CLOSE_BUTTON)
    .height(CLOSE_BUTTON)
    .padding(0)
    .on_press(M::from(Message::Close))
    .style(palette::button::ghost);
    container(
        row![
            container(
                text(title)
                    .size(TITLE_SIZE)
                    .line_height(Pixels(TITLE_LINE_HEIGHT))
                    .font(FONT_SANS_SEMIBOLD)
                    .wrapping(Wrapping::None)
            )
            .width(Fill)
            .clip(true),
            close,
        ]
        .spacing(TITLE_GAP)
        .align_y(Center),
    )
    .height(HEADER_HEIGHT - 1.0)
    .center_y(HEADER_HEIGHT - 1.0)
    .padding(Padding {
        left: HEADER_PADDING_X,
        right: HEADER_PADDING_X,
        ..Padding::ZERO
    })
    .into()
}

/// Publishes `on_escape` for an Escape that no widget of `content` took, and takes it, so
/// the window's Escape ladder does not see it too.
struct OnEscape<'a, M> {
    content: Element<'a, M>,
    on_escape: M,
}

impl<M: Clone> Widget<M, Theme, iced::Renderer> for OnEscape<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::stateless()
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
        shell: &mut Shell<'_, M>,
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
        if !shell.is_event_captured()
            && let Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Escape),
                ..
            }) = event
        {
            shell.publish(self.on_escape.clone());
            shell.capture_event();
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
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, M: Clone + 'a> From<OnEscape<'a, M>> for IcedElement<'a, M, Theme, iced::Renderer> {
    fn from(widget: OnEscape<'a, M>) -> Self {
        Self::new(widget)
    }
}
