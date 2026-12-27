//! Settings → Themes (Settings spec §6.3, rows 1 and 2): the "Base theme" section, five
//! swatches with the original's tooltips (`ThemeSelector.tsx:82-133`, `ThemeButton.tsx`,
//! `ThemeSelector.module.css`) and "Sync theme across devices" (`BaseThemeSection.tsx:44-67`);
//! then, in place of "Your themes" and every section after it, the user's own CSS theme
//! ([`super::custom_theme`], D8), or one sentence where themes cannot be kept.
//!
//! ```text
//! Base theme
//! (●)  (●)  (●)  (●)  (↺)          56 px swatches, 12 px apart; the chosen one ringed
//! Sync theme across devices   [on]  and ticked
//! Custom themes are not available in Flaxative yet.
//! ```
//!
//! A swatch picks its theme (the store's `AppearanceAction::SetTheme`: the account's `theme`
//! while syncing, else this machine's); once a swatch has been clicked, Left and Right pick
//! the previous and next one, wrapping around (`ThemeSelector.tsx:144-162`).
//!
//! With several accounts the window's appearance is the appearance account's, the first in
//! rail order (multi-instance plan, decision 11), and the page starts with the original's
//! "This account" section (`ThisAccountSection.tsx`, before "Base theme" as in
//! `ThemesTab.tsx`) for the account in front: for the appearance account it holds "Sync theme
//! across devices", which leaves "Base theme"; for any other account "Use the desktop app
//! theme for this account", on and disabled, with "The window follows {label}.". A swatch
//! picks the appearance account's theme whichever account is in front.
//!
//! ```text
//! This account
//! Use the desktop app theme for this account   [on, disabled]
//! The window follows elsewhere.example.
//! Base theme
//! (●)  (●)  (●)  (●)  (↺)
//! ```

use flaxative_core::UserAction;
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::appearance::AppearanceAction;
use fluxer_proto::Theme as ThemeChoice;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::keyboard::{self, key};
use iced::widget::tooltip::Position;
use iced::widget::{Column, button, column, container, row, svg, toggler};
use iced::{Event, Length, Rectangle, Size, Vector, border, mouse};

use super::notifications::form_row;
use super::{body_text, section};
use crate::Element;
use crate::theme::icons::{self, IconName};
use crate::theme::palette::{self, swatch};
use crate::theme::{DARK, Theme};
use crate::widgets::tooltip::tooltip_for;

/// `BASE_THEME_SECTION_DESCRIPTOR` (`settings_utils/section_registry/ThemesSections.ts:18-21`).
pub const BASE_THEME: &str = "Base theme";
/// `SYNC_THEME_ACROSS_DEVICES_DESCRIPTOR` (`BaseThemeSection.tsx:19-22`).
pub const SYNC_THEME: &str = "Sync theme across devices";
/// `WHEN_ENABLED_THEME_CHANGES_WILL_SYNC_TO_ALL_DESCRIPTOR` (`BaseThemeSection.tsx:23-26`).
pub const SYNC_THEME_DESCRIPTION: &str =
    "Theme changes sync to all your devices. Off keeps this device on its own theme.";
/// What stands in for "Your themes" and the sections after it where themes cannot be kept (new
/// string, spec §6.3 and §18 Q2).
pub const CUSTOM_THEMES: &str = flaxative_core::product_text!("Custom themes are not available in ", " yet.");
/// `THIS_ACCOUNT_SECTION_DESCRIPTOR` (`section_registry/ThemesSections.ts:13-16`).
pub const THIS_ACCOUNT: &str = "This account";
/// `USE_DESKTOP_APP_THEME_DESCRIPTOR` (`ThemeSettingsMessageDescriptors.ts:20-21`).
pub const USE_DESKTOP_APP_THEME: &str = "Use the desktop app theme for this account";

/// The hint under [`USE_DESKTOP_APP_THEME`] for an account that is not the appearance
/// account (new string, multi-instance plan decision 11): `label` is the appearance
/// account's.
#[must_use]
pub fn follows_hint(label: &str) -> String {
    format!("The window follows {label}.")
}

/// The "This account" section, shown only with several accounts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThisAccount {
    /// The account in front is the appearance account: "Sync theme across devices".
    Sync,
    /// Another account is in front: "Use the desktop app theme for this account", on and
    /// disabled, with [`follows_hint`] of the appearance account's label.
    FollowsWindow { label: String },
}

/// The "This account" section for the store `app`: `None` with one account (nothing
/// changes, multi-instance spec §1), else as the account in front relates to the appearance
/// account (the first in rail order).
#[must_use]
pub fn this_account(app: &flaxative_core::App) -> Option<ThisAccount> {
    let machine = &app.machine;
    if machine.accounts.len() < 2 {
        return None;
    }
    let first = machine.accounts.first()?;
    let appearance = machine.appearance.account.unwrap_or(first.key);
    if machine.front.is_none_or(|front| front == appearance) {
        return Some(ThisAccount::Sync);
    }
    let label = machine
        .accounts
        .iter()
        .find(|brief| brief.key == appearance)
        .unwrap_or(first)
        .label
        .clone();
    Some(ThisAccount::FollowsWindow { label })
}

/// The swatches in the original's order, which the arrow keys follow.
pub const ORDER: [ThemeChoice; 5] = [
    ThemeChoice::Dark,
    ThemeChoice::DarkLegacy,
    ThemeChoice::Coal,
    ThemeChoice::Light,
    ThemeChoice::System,
];

/// `.themeButton { height: 3.5rem; width: 3.5rem; border: 0.125rem solid }`.
const SWATCH: f32 = 56.0;
const SWATCH_BORDER: f32 = 2.0;
/// `.themeButtonCheckmark`: 1.25 rem, 0.25 rem past the swatch's top and end.
const CHECK: f32 = 20.0;
const CHECK_OUTSET: f32 = 4.0;
/// `.themeButtonCheckmarkIcon`, `remFromPx(12)`.
const CHECK_GLYPH: f32 = 12.0;
/// The System swatch's icon (`size: 24`).
const SYSTEM_GLYPH: f32 = 24.0;
/// `.themeButtonGroup { gap: 0.75rem }`, less the checkmark's outset each cell carries.
const SWATCH_GAP: f32 = 12.0 - CHECK_OUTSET;

/// One swatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swatch {
    pub theme: ThemeChoice,
    /// Its accessible name (`*_THEME_DESCRIPTOR`).
    pub label: &'static str,
    /// What its tooltip says (`USE_*_DESCRIPTOR`, `ThemeSelector.tsx:20-60`).
    pub tooltip: &'static str,
    /// A light swatch (`isLight`): a `--border-color` ring and a black icon.
    pub light: bool,
}

/// The five swatches; "System" as the desktop prefers (`system_dark`: dark, or nothing
/// reported).
#[must_use]
pub fn swatches(system_dark: bool) -> [Swatch; 5] {
    [
        Swatch {
            theme: ThemeChoice::Dark,
            label: "Dark theme",
            tooltip: "Use dark theme",
            light: false,
        },
        Swatch {
            theme: ThemeChoice::DarkLegacy,
            label: "Dark (legacy) theme",
            tooltip: "Use legacy dark theme (original neutral gray palette)",
            light: false,
        },
        Swatch {
            theme: ThemeChoice::Coal,
            label: "Coal theme",
            tooltip: "Use coal theme (pitch-black surfaces)",
            light: false,
        },
        Swatch {
            theme: ThemeChoice::Light,
            label: "Light theme",
            tooltip: "Use light theme",
            light: true,
        },
        Swatch {
            theme: ThemeChoice::System,
            // `SYSTEM_THEME_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts:510-511`).
            label: "System theme",
            tooltip: if system_dark {
                "System: dark theme (automatically sync with your system's dark/light preference)"
            } else {
                "System: light theme (automatically sync with your system's dark/light preference)"
            },
            light: !system_dark,
        },
    ]
}

/// Whether "System" stands for a dark desktop: a reported dark scheme, or none reported at
/// all, as the shell's theme resolves it (`app::app_theme`; Linux shows Dark until a
/// colour-scheme reader exists, #1201).
#[must_use]
pub fn system_is_dark(scheme: Option<iced::theme::Mode>) -> bool {
    !matches!(
        scheme,
        Some(iced::theme::Mode::Light | iced::theme::Mode::None)
    )
}

/// The swatch after (`forward`) or before `current`, wrapping around; a theme not in
/// [`ORDER`] counts as the first (`Math.max(order.indexOf(…), 0)`).
#[must_use]
pub fn cycle(current: ThemeChoice, forward: bool) -> ThemeChoice {
    let index = ORDER
        .iter()
        .position(|theme| *theme == current)
        .unwrap_or(0);
    let len = ORDER.len();
    let next = if forward {
        (index + 1) % len
    } else {
        (index + len - 1) % len
    };
    ORDER[next]
}

/// What the Themes page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemesModel {
    /// The swatch shown as chosen.
    pub selected: ThemeChoice,
    /// "Sync theme across devices".
    pub sync: bool,
}

/// The page for the store `app`.
#[must_use]
pub fn model(app: &flaxative_core::App) -> ThemesModel {
    let page = settings_pages::appearance_page(app);
    ThemesModel {
        selected: page.theme,
        sync: page.theme_sync,
    }
}

/// What the user did on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// A swatch was clicked, or an arrow key moved to it.
    Pick(ThemeChoice),
    /// "Sync theme across devices" was flipped.
    Sync(bool),
}

/// The store's action for `message`; `None` for the swatch already chosen
/// (`if (theme === selectedTheme) return`).
#[must_use]
pub fn update(message: Message, app: &flaxative_core::App) -> Option<UserAction> {
    let action = match message {
        Message::Pick(theme) if theme == model(app).selected => return None,
        Message::Pick(theme) => AppearanceAction::SetTheme(theme),
        Message::Sync(on) => AppearanceAction::SetThemeSync(on),
    };
    Some(UserAction::Settings(SettingsAction::Appearance(action)))
}

/// Draws the page where themes cannot be kept: [`base_view`], then the sentence.
pub fn view<'a>(model: &ThemesModel, app: &flaxative_core::App) -> Element<'a, Message> {
    column![base_view(model, app), body_text(CUSTOM_THEMES)]
        .spacing(DARK.spacing.s6)
        .into()
}

/// "Base theme" with the swatches and the sync switch. The swatches' colours follow the
/// account's saturation factor, "System" the desktop's scheme as the shell last heard it
/// ([`palette::view_scheme`]).
pub fn base_view<'a>(model: &ThemesModel, app: &flaxative_core::App) -> Element<'a, Message> {
    let this_account = this_account(app);
    // A factor between 0 and 1: `f32` is plenty.
    #[expect(clippy::cast_possible_truncation, reason = "a factor between 0 and 1")]
    let saturation = settings_pages::appearance(app).saturation_factor as f32;
    let system_dark = system_is_dark(palette::view_scheme());
    let swatches = swatches(system_dark)
        .into_iter()
        .fold(row![].spacing(SWATCH_GAP), |group, item| {
            group.push(swatch_view(item, model.selected, system_dark, saturation))
        });
    let switch = || {
        form_row(
            SYNC_THEME,
            Some(SYNC_THEME_DESCRIPTION),
            toggler(model.sync)
                .size(20)
                .on_toggle(Message::Sync)
                .style(palette::toggler::form)
                .into(),
        )
    };
    let mut content: Column<'a, Message, Theme> = column![Element::new(Keys {
        content: swatches.into(),
        current: model.selected,
    })]
    .spacing(DARK.spacing.s4);
    let mut page: Column<'a, Message, Theme> = column![].spacing(DARK.spacing.s6);
    match this_account {
        None => content = content.push(switch()),
        Some(ThisAccount::Sync) => {
            page = page.push(section(THIS_ACCOUNT, None, Some(switch())));
        }
        Some(ThisAccount::FollowsWindow { label }) => {
            // On and disabled: no `on_toggle`.
            let row = form_row(
                USE_DESKTOP_APP_THEME,
                Some(&follows_hint(&label)),
                toggler(true).size(20).style(palette::toggler::form).into(),
            );
            page = page.push(section(THIS_ACCOUNT, None, Some(row)));
        }
    }
    page.push(section(BASE_THEME, None, Some(content.into())))
        .into()
}

/// One swatch (`ThemeButton`): its colour in a ring (the brand's when chosen, else
/// `--border-color` on a light swatch and white on a dark one), the System icon, the tick of
/// the chosen one; its tooltip above it.
fn swatch_view<'a>(
    item: Swatch,
    selected: ThemeChoice,
    system_dark: bool,
    saturation: f32,
) -> Element<'a, Message> {
    let chosen = item.theme == selected;
    let fill = swatch::color(item.theme, system_dark, saturation);
    let light = item.light;
    let icon: Element<'a, Message> = if item.theme == ThemeChoice::System {
        let color = if light {
            swatch::ICON_ON_LIGHT
        } else {
            swatch::ICON_ON_DARK
        };
        svg(icons::svg(IconName::ArrowCounterClockwise))
            .width(SYSTEM_GLYPH)
            .height(SYSTEM_GLYPH)
            .style(move |_: &Theme, _| svg::Style { color: Some(color) })
            .into()
    } else {
        iced::widget::space().into()
    };
    let circle = button(container(icon).center(SWATCH - 2.0 * SWATCH_BORDER))
        .width(SWATCH)
        .height(SWATCH)
        .padding(0)
        .on_press(Message::Pick(item.theme))
        .style(move |theme: &Theme, _status| {
            let colors = theme.colors();
            let ring = if chosen {
                colors.brand_primary_foreground
            } else if light {
                colors.border_color
            } else {
                swatch::DARK_BORDER
            };
            button::Style {
                background: Some(fill.into()),
                border: border::rounded(theme.tokens().radii.full)
                    .width(SWATCH_BORDER)
                    .color(ring),
                ..button::Style::default()
            }
        });
    let tick: Element<'a, Message> = if chosen {
        container(
            svg(icons::svg(IconName::Check))
                .width(CHECK_GLYPH)
                .height(CHECK_GLYPH)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().brand_primary_fill),
                }),
        )
        .center(CHECK)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().brand_primary.into()),
            border: border::rounded(theme.tokens().radii.full),
            ..container::Style::default()
        })
        .into()
    } else {
        iced::widget::space().into()
    };
    // The cell is the swatch plus the tick's outset above it and after it.
    let cell = iced::widget::stack![
        container(circle).padding(iced::Padding {
            top: CHECK_OUTSET,
            ..iced::Padding::ZERO
        }),
        container(tick)
            .width(SWATCH + CHECK_OUTSET)
            .align_x(iced::alignment::Horizontal::Right),
    ]
    .width(SWATCH + CHECK_OUTSET)
    .height(SWATCH + CHECK_OUTSET);
    tooltip_for(cell, item.tooltip, Position::Top).into()
}

/// The swatch group's keyboard: once the pointer has pressed inside it, Left and Right pick
/// the previous and next swatch (`handleKeyDown`), until a press elsewhere.
struct Keys<'a> {
    content: Element<'a, Message>,
    current: ThemeChoice,
}

/// Whether the group has the keyboard.
#[derive(Default)]
struct Focus {
    focused: bool,
}

impl Widget<Message, Theme, iced::Renderer> for Keys<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Focus>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Focus::default())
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
        let child = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(child.size(), vec![child])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = layout.children().next() {
            self.content
                .as_widget_mut()
                .operate(&mut tree.children[0], child, renderer, operation);
        }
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
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(_)) => {
                tree.state.downcast_mut::<Focus>().focused = cursor.is_over(layout.bounds());
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(named @ (key::Named::ArrowLeft | key::Named::ArrowRight)),
                ..
            }) if tree.state.downcast_ref::<Focus>().focused => {
                let forward = *named == key::Named::ArrowRight;
                shell.publish(Message::Pick(cycle(self.current, forward)));
                shell.capture_event();
                return;
            }
            _ => {}
        }
        if let Some(child) = layout.children().next() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                child,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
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
        if let Some(child) = layout.children().next() {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child,
                cursor,
                viewport,
            );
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
        layout
            .children()
            .next()
            .map_or(mouse::Interaction::None, |child| {
                self.content.as_widget().mouse_interaction(
                    &tree.children[0],
                    child,
                    cursor,
                    viewport,
                    renderer,
                )
            })
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let child = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            child,
            renderer,
            viewport,
            translation,
        )
    }
}
