//! The rows of a settings form, shared by the user settings (`screens::settings`) and the
//! community and channel settings (Server administration): a section with its title, a
//! labelled value, a switch row, a group of radio buttons with descriptions, the dropdown of
//! [`Choice`]s and the searchable [`select`] (the channel, role and region pickers).
//!
//! The section, the labelled value, the switch row and the dropdown are the ones the user
//! settings drew (`SettingsSection.module.css`, the web app's form `Switch`, its
//! `Combobox`), moved here unchanged; `screens::settings` re-exports them under their old
//! names.

use std::fmt;

use iced::widget::{
    Column, button, column, container, image, pick_list, radio, row, scrollable, space, svg, text,
    text_input as iced_input, toggler,
};
use iced::{Background, Border, Center, Color, Fill, Padding, Pixels, Size, Vector, border, mouse};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette::mix;
use crate::theme::{DARK, Theme, palette};
use crate::widgets::stateful::Stateful;

/// `.sectionTitle { font-size: 1.125rem; line-height: 1.3 }`.
const SECTION_TITLE_SIZE: f32 = 18.0;
/// `.sectionDescription { font-size: 0.875rem; line-height: 1.35 }`, also the size of a
/// panel's own text.
pub const BODY_SIZE: f32 = 14.0;
pub const BODY_LINE_HEIGHT: f32 = 19.0;
/// The radio buttons' circle (`MenuItemRadio`, the settings' radio rows).
const RADIO_SIZE: f32 = 18.0;
/// A radio's description under its label: indented past the circle and its gap.
const RADIO_DESCRIPTION_INDENT: f32 = 26.0;
/// The select's field: the form `Input`'s 40 px.
pub const SELECT_HEIGHT: f32 = 40.0;
/// The select's list: at most this high, then it scrolls (`Combobox` `maxMenuHeight`).
const SELECT_LIST_MAX_HEIGHT: f32 = 300.0;
/// A row of the select's list.
const SELECT_ROW_HEIGHT: f32 = 36.0;
/// The select's caret.
const CARET: f32 = 16.0;
/// `.input { border-radius: 0.5rem }`, the list card's too.
const RADIUS: f32 = 8.0;
/// What the select's list says when nothing matches the query (`FormCombobox`
/// `NO_RESULTS_FOUND_DESCRIPTOR`).
pub const NO_RESULTS: &str = "No results found";
/// What the select's field shows while nothing is chosen (`FormCombobox`
/// `SELECT_DESCRIPTOR`).
pub const SELECT_PLACEHOLDER: &str = "Select…";

/// A settings section (`SettingsSection.module.css`): its title, an optional description and
/// its content.
pub fn section<'a, M: 'a>(
    title: &str,
    description: Option<&str>,
    content: Option<Element<'a, M>>,
) -> Element<'a, M> {
    section_with_action(title, description, None, content)
}

/// A [`section`] with `action` at the end of its title row (`SettingsSection`'s `actions`,
/// `.sectionActions`: the slider reset of Appearance → "App zoom level").
pub fn section_with_action<'a, M: 'a>(
    title: &str,
    description: Option<&str>,
    action: Option<Element<'a, M>>,
    content: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let spacing = DARK.spacing;
    let title: Element<'a, M> = text(title.to_owned())
        .size(SECTION_TITLE_SIZE)
        .line_height(1.3)
        .font(FONT_SANS_SEMIBOLD)
        .into();
    let title = match action {
        Some(action) => row![container(title).width(Fill), action]
            .spacing(spacing.s2)
            .align_y(Center)
            .into(),
        None => title,
    };
    // `.sectionHeader { gap: var(--spacing-1) }`
    let heading = column![title]
        .push(description.map(body_text))
        .spacing(spacing.s1);
    // `.section { gap: var(--spacing-4) }`
    column![heading]
        .push(content)
        .spacing(spacing.s4)
        .width(Fill)
        .into()
}

/// A paragraph in `--text-secondary` (`.sectionDescription`).
pub fn body_text<'a, M: 'a>(content: &str) -> Element<'a, M> {
    text(content.to_owned())
        .size(BODY_SIZE)
        .line_height(Pixels(BODY_LINE_HEIGHT))
        .style(palette::text::secondary)
        .into()
}

/// A labelled value on one line: the label on the left in `--text-secondary`.
pub fn labelled<'a, M: 'a>(label: &str, value: Element<'a, M>) -> Element<'a, M> {
    row![
        text(label.to_owned())
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .width(120)
            .style(palette::text::secondary),
        value,
        space().width(Fill),
    ]
    .spacing(DARK.spacing.s3)
    .align_y(Center)
    .into()
}

/// A switch with its label on the left, like the web app's form `Switch`.
pub fn switch_row<'a, M: 'a>(
    label: &str,
    value: bool,
    on_toggle: impl Fn(bool) -> M + 'a,
) -> Element<'a, M> {
    row![
        text(label.to_owned())
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .width(Fill),
        toggler(value).size(20).on_toggle(on_toggle),
    ]
    .spacing(DARK.spacing.s3)
    .align_y(Center)
    .into()
}

/// A group of radio buttons, one per `(value, label, description)`, the one equal to
/// `selected` checked; picking one sends `on_pick` with its value. A description is drawn
/// under its label in `--text-secondary`, as the settings' radio rows (the spoiler choice).
/// [`radio_options`] with nothing disabled.
pub fn radio_group<'a, T, M>(
    options: &[(T, &str, Option<&str>)],
    selected: Option<T>,
    on_pick: impl Fn(T) -> M + Clone + 'a,
) -> Element<'a, M>
where
    T: Copy + Eq + 'a,
    M: Clone + 'a,
{
    let options: Vec<RadioOption<'_, T>> = options
        .iter()
        .map(|&(value, label, description)| RadioOption {
            value,
            label,
            description,
            disabled: false,
        })
        .collect();
    radio_options(&options, selected, false, on_pick)
}

/// One radio of a group ([`radio_options`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RadioOption<'a, T> {
    pub value: T,
    pub label: &'a str,
    /// Drawn under the label in `--text-secondary`.
    pub description: Option<&'a str>,
    /// Greyed, and cannot be picked (`RadioGroup`'s `disabled` option).
    pub disabled: bool,
}

/// `.radioGroupOption[data-disabled] { opacity: 0.55 }` (`RadioGroup.module.css:81-84`).
const RADIO_DISABLED_OPACITY: f32 = 0.55;

/// As [`radio_group`], with options that can be greyed: a disabled one is drawn at 55 %
/// opacity with its texts in `--text-secondary` (`RadioGroup.module.css:81-90`), takes no
/// pointer and cannot be picked; it stays checked when it is the selected one.
/// `group_disabled` greys them all.
pub fn radio_options<'a, T, M>(
    options: &[RadioOption<'_, T>],
    selected: Option<T>,
    group_disabled: bool,
    on_pick: impl Fn(T) -> M + Clone + 'a,
) -> Element<'a, M>
where
    T: Copy + Eq + 'a,
    M: Clone + 'a,
{
    let spacing = DARK.spacing;
    let mut group = Column::new().spacing(spacing.s3);
    for option in options {
        let disabled = group_disabled || option.disabled;
        let on_pick = on_pick.clone();
        let mut choice = radio(option.label, option.value, selected, on_pick)
            .size(RADIO_SIZE)
            .spacing(spacing.s2)
            .text_size(BODY_SIZE)
            .font(FONT_SANS_MEDIUM);
        if disabled {
            choice = choice.style(|theme: &Theme, status| {
                let style = palette::radio::default(theme, status);
                radio::Style {
                    background: style.background.scale_alpha(RADIO_DISABLED_OPACITY),
                    dot_color: style.dot_color.scale_alpha(RADIO_DISABLED_OPACITY),
                    border_color: style.border_color.scale_alpha(RADIO_DISABLED_OPACITY),
                    text_color: Some(
                        theme
                            .colors()
                            .text_secondary
                            .scale_alpha(RADIO_DISABLED_OPACITY),
                    ),
                    ..style
                }
            });
        }
        let mut item = column![choice].spacing(spacing.s1);
        if let Some(description) = option.description {
            item = item.push(
                container(text(description.to_owned()).size(BODY_SIZE - 1.0).style(
                    move |theme: &Theme| {
                        let color = theme.colors().text_secondary;
                        text::Style {
                            color: Some(if disabled {
                                color.scale_alpha(RADIO_DISABLED_OPACITY)
                            } else {
                                color
                            }),
                        }
                    },
                ))
                .padding(Padding {
                    left: RADIO_DESCRIPTION_INDENT,
                    ..Padding::ZERO
                }),
            );
        }
        group = group.push(if disabled {
            inert(item.into())
        } else {
            item.into()
        });
    }
    group.into()
}

/// `content` drawn and laid out as it is, but deaf: it sees no event and no pointer, and
/// shows the not-allowed cursor (`cursor: not-allowed`).
fn inert<'a, M: 'a>(content: Element<'a, M>) -> Element<'a, M> {
    Element::new(Inert { content })
}

struct Inert<'a, M> {
    content: Element<'a, M>,
}

impl<M> iced::advanced::Widget<M, Theme, iced::Renderer> for Inert<'_, M> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<iced::Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<iced::Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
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
        self.content.as_widget().draw(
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
        layout: iced::advanced::Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &iced::Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::NotAllowed
        } else {
            mouse::Interaction::None
        }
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

/// One entry of a settings dropdown: its value, its label, and whether it can be picked
/// (the original's `ComboboxOption.isDisabled`). iced's `pick_list` cannot grey an entry
/// out, so a disabled one is listed and picking it does nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice<T> {
    pub value: T,
    pub label: String,
    pub disabled: bool,
    /// An image before the label (a voice region's flag), in a [`select`].
    pub icon: Option<svg::Handle>,
    /// A round picture before the label (a community's icon), in a [`select`].
    pub picture: Option<ChoicePicture>,
    /// More text a [`select`]'s search matches besides the label (a voice region's id).
    pub keywords: Option<String>,
}

impl<T> Choice<T> {
    /// An entry that can be picked.
    pub fn new(value: T, label: impl Into<String>) -> Self {
        Self {
            value,
            label: label.into(),
            disabled: false,
            icon: None,
            picture: None,
            keywords: None,
        }
    }

    /// Listed, but cannot be picked when `disabled`.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// With `icon` before its label.
    #[must_use]
    pub fn icon(mut self, icon: Option<svg::Handle>) -> Self {
        self.icon = icon;
        self
    }

    /// With `picture` before its label, round, 28 px (the "Profile type" selector's
    /// communities, `ProfileTypeSelector.tsx:33-64`).
    #[must_use]
    pub fn picture(mut self, picture: Option<ChoicePicture>) -> Self {
        self.picture = picture;
        self
    }

    /// Also found by `keywords`.
    #[must_use]
    pub fn keywords(mut self, keywords: impl Into<String>) -> Self {
        self.keywords = Some(keywords.into());
        self
    }

    /// Whether a search for `query` (lowercase, trimmed) finds it: its label or its keywords
    /// contain it.
    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || self.label.to_lowercase().contains(query)
            || self
                .keywords
                .as_deref()
                .is_some_and(|keywords| keywords.to_lowercase().contains(query))
    }
}

/// A picture before a [`select`] entry's label, round, 28 px: a loaded image, or an acronym
/// on the dark disc of `ProfileTypeSelector.module.css:45-54`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChoicePicture {
    Image(image::Handle),
    /// The letters to draw (`screens::main::model::acronym` of the name).
    Acronym(String),
}

impl<T> fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

/// A dropdown of `choices` showing the one whose value is `selected`; picking an entry
/// sends `on_pick` with its value. Whoever takes the message ignores a disabled entry: it
/// is the store's state that says what can be picked.
pub fn dropdown<'a, T, M>(
    choices: &[Choice<T>],
    selected: &T,
    width: f32,
    on_pick: impl Fn(T) -> M + 'a,
) -> Element<'a, M>
where
    T: Clone + PartialEq + 'a,
    M: Clone + 'a,
{
    let current = choices
        .iter()
        .find(|choice| choice.value == *selected)
        .cloned();
    pick_list(choices.to_vec(), current, move |choice: Choice<T>| {
        on_pick(choice.value)
    })
    .text_size(BODY_SIZE)
    .width(width)
    .into()
}

/// The entries of `choices` whose label (or keywords) contains `query`, ignoring case and
/// the spaces around it, in their order; all of them for an empty query.
#[must_use]
pub fn filter<'c, T>(choices: &'c [Choice<T>], query: &str) -> Vec<&'c Choice<T>> {
    let query = query.trim().to_lowercase();
    choices
        .iter()
        .filter(|choice| choice.matches(&query))
        .collect()
}

/// What a [`select`] keeps between frames.
#[derive(Clone, Debug, Default)]
struct SelectState {
    query: String,
    open: bool,
}

#[derive(Clone, Debug)]
enum SelectEvent {
    Query(String),
    Open,
    Pick(usize),
    Dismiss,
}

/// A searchable dropdown (the original's `Combobox` with `isSearchable`): the field shows
/// the entry whose value is `selected`; a click opens the list under it, typing filters it
/// ([`filter`]), a click on an entry sends `on_pick` with its value and closes it; Escape or
/// a click elsewhere closes it. Disabled entries are listed, greyed, and cannot be picked.
/// [`Select::disabled`] greys the whole field, which then never opens.
pub fn select<'a, T, M>(
    choices: &[Choice<T>],
    selected: Option<&T>,
    on_pick: impl Fn(T) -> M + 'a,
) -> Select<'a, T, M>
where
    T: Clone + PartialEq + 'a,
    M: 'a,
{
    Select {
        choices: choices.to_vec(),
        selected: selected.cloned(),
        on_pick: Box::new(on_pick),
        disabled: false,
    }
}

/// A [`select`] being built; it becomes an [`Element`].
pub struct Select<'a, T, M> {
    choices: Vec<Choice<T>>,
    selected: Option<T>,
    on_pick: Box<dyn Fn(T) -> M + 'a>,
    disabled: bool,
}

impl<T, M> Select<'_, T, M> {
    /// Greyed (half opacity, `ProfileTypeSelector.module.css` `.disabled`) and shut when
    /// `disabled`: a click neither opens the list nor focuses the search.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// `.disabled { opacity: 0.5 }` (`ProfileTypeSelector.module.css:7-9`).
const SELECT_DISABLED_OPACITY: f32 = 0.5;

/// What the field shows of the chosen entry.
#[derive(Clone)]
struct Chosen {
    label: String,
    icon: Option<svg::Handle>,
    picture: Option<ChoicePicture>,
}

impl<'a, T, M> From<Select<'a, T, M>> for Element<'a, M>
where
    T: Clone + PartialEq + 'a,
    M: 'a,
{
    fn from(select: Select<'a, T, M>) -> Self {
        let Select {
            choices,
            selected,
            on_pick,
            disabled,
        } = select;
        let chosen = selected
            .and_then(|selected| choices.iter().find(|choice| choice.value == selected))
            .map(|choice| Chosen {
                label: choice.label.clone(),
                icon: choice.icon.clone(),
                picture: choice.picture.clone(),
            });
        if disabled {
            // No list, no search: the field alone, deaf.
            return Stateful::owned(
                SelectState::default,
                move |state: &SelectState| select_field(state, chosen.as_ref(), true),
                |_state: &mut SelectState, _event: SelectEvent| None,
            )
            .into();
        }
        let listed = choices.clone();
        Stateful::owned(
            SelectState::default,
            move |state: &SelectState| select_field(state, chosen.as_ref(), false),
            move |state: &mut SelectState, event: SelectEvent| match event {
                SelectEvent::Query(query) => {
                    state.query = query;
                    state.open = true;
                    None
                }
                SelectEvent::Open => {
                    state.open = true;
                    None
                }
                SelectEvent::Dismiss => {
                    state.open = false;
                    state.query.clear();
                    None
                }
                SelectEvent::Pick(index) => {
                    let choice = choices.get(index).filter(|choice| !choice.disabled)?;
                    state.open = false;
                    state.query.clear();
                    Some(on_pick(choice.value.clone()))
                }
            },
        )
        .overlay(move |state: &SelectState, anchor| {
            state
                .open
                .then(|| select_list(&listed, &state.query, anchor.width))
        })
        .on_press(SelectEvent::Open)
        .on_press_outside(SelectEvent::Dismiss)
        .dismiss(SelectEvent::Dismiss)
        .into()
    }
}

/// The select's field: the query box, with the chosen entry as its placeholder (in
/// `--text-primary` while the list is closed) or [`SELECT_PLACEHOLDER`] when there is
/// none, and the caret. `disabled`: at half opacity, and the box takes no input.
fn select_field<'x>(
    state: &SelectState,
    chosen: Option<&Chosen>,
    disabled: bool,
) -> Element<'x, SelectEvent> {
    // The chosen entry reads as a value while the list is closed; "Select…" as a placeholder.
    let open = state.open;
    let muted = open || chosen.is_none();
    let alpha = if disabled {
        SELECT_DISABLED_OPACITY
    } else {
        1.0
    };
    // The chosen entry's image or picture, before its label while the list is closed
    // (`renderValue`).
    let picture = chosen
        .and_then(|chosen| chosen.picture.clone())
        .filter(|_| !open);
    let icon = chosen
        .and_then(|chosen| chosen.icon.clone())
        .filter(|_| !open && picture.is_none());
    let (input_size, input_padding) = if picture.is_some() {
        // `.guildOption { gap: var(--spacing-1) }`, `.guildOptionLabel { 0.9rem }`.
        (
            CHOICE_PICTURE_LABEL_SIZE,
            Padding {
                top: 10.0,
                bottom: 10.0,
                left: CHOICE_PICTURE_GAP,
                right: 12.0,
            },
        )
    } else {
        (BODY_SIZE, Padding::from([10, 12]))
    };
    let mut input = iced_input(
        chosen.map_or(SELECT_PLACEHOLDER, |chosen| chosen.label.as_str()),
        &state.query,
    )
    .size(input_size)
    .line_height(Pixels(20.0))
    .padding(input_padding)
    .width(Fill)
    .style(move |theme: &Theme, _status| {
        let colors = theme.colors();
        iced_input::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border::default(),
            icon: colors.text_tertiary.scale_alpha(alpha),
            placeholder: if muted {
                colors.text_tertiary_muted
            } else {
                colors.text_primary
            }
            .scale_alpha(alpha),
            value: colors.text_primary.scale_alpha(alpha),
            selection: colors.text_selection,
        }
    });
    if !disabled {
        input = input.on_input(SelectEvent::Query);
    }
    let caret = iced::widget::svg(icons::svg(IconName::CaretDown))
        .width(CARET)
        .height(CARET)
        .opacity(alpha)
        .style(palette::svg::icon_muted);
    let icon = icon.map(|icon| {
        container(choice_icon(icon, alpha)).padding(Padding {
            left: 12.0,
            ..Padding::ZERO
        })
    });
    let picture = picture.map(|picture| {
        container(choice_picture(picture, alpha)).padding(Padding {
            // The field's 12 px, then `.guildOption`'s `padding: 0 var(--spacing-1)`.
            left: 12.0 + CHOICE_PICTURE_GAP,
            ..Padding::ZERO
        })
    });
    container(
        row![]
            .push(icon)
            .push(picture)
            .push(input)
            .push(caret)
            .align_y(Center)
            .padding(Padding {
                right: 12.0,
                ..Padding::ZERO
            }),
    )
    .height(SELECT_HEIGHT)
    .width(Fill)
    .style(move |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_tertiary.scale_alpha(alpha).into()),
            border: border::rounded(RADIUS).width(1).color(
                if open {
                    colors.background_modifier_accent_focus
                } else {
                    colors.background_modifier_accent
                }
                .scale_alpha(alpha),
            ),
            ..container::Style::default()
        }
    })
    .into()
}

/// `.regionOption { gap: 0.5rem }`, `.regionEmoji { 1.25rem }` (`RtcRegionSelect.module.css`).
const CHOICE_ICON_GAP: f32 = 8.0;
const CHOICE_ICON: f32 = 20.0;
/// `.guildAvatar, .guildAvatarPlaceholder { height: 1.75rem; width: 1.75rem }`
/// (`ProfileTypeSelector.module.css:31-38`).
pub const CHOICE_PICTURE: f32 = 28.0;
/// `.guildOption { gap: var(--spacing-1) }` (`ProfileTypeSelector.module.css:17-24`).
const CHOICE_PICTURE_GAP: f32 = 4.0;
/// `.guildOptionLabel { font-size: 0.9rem }` (`ProfileTypeSelector.module.css:56-58`).
const CHOICE_PICTURE_LABEL_SIZE: f32 = 14.4;
/// A row of the list with a picture: its 28 px in the row's 36 px.
const CHOICE_PICTURE_ROW_PADDING: f32 = (SELECT_ROW_HEIGHT - CHOICE_PICTURE) / 2.0;
/// The id of a [`ChoicePicture`]'s 28 px box, in the field and in the list.
pub const CHOICE_PICTURE_ID: &str = "form-choice-picture";
/// `GuildAcronym`'s sizes by letter count, for a 48 px icon
/// (`GUILD_ACRONYM_FONT_SIZES_PX`, as `screens::main::guild_rail`), scaled to the picture.
const ACRONYM_SIZES: [f32; 6] = [18.0, 18.0, 16.0, 14.0, 12.0, 10.0];
/// `GUILD_ACRONYM_REFERENCE_ICON_SIZE_PX`.
const ACRONYM_REFERENCE_ICON: f32 = 48.0;
/// An entry's image.
fn choice_icon<'x>(icon: svg::Handle, alpha: f32) -> Element<'x, SelectEvent> {
    iced::widget::svg(icon)
        .width(CHOICE_ICON)
        .height(CHOICE_ICON)
        .opacity(alpha)
        .into()
}

/// An entry's picture: the image, round and covering its 28 px, or the acronym in white on
/// `color-mix(in srgb, #0f1014 80%, var(--background-header-secondary) 20%)` with a 1 px
/// `--background-modifier-accent` border (`ProfileTypeSelector.module.css:31-54`).
fn choice_picture<'x>(picture: ChoicePicture, alpha: f32) -> Element<'x, SelectEvent> {
    let content: Element<'x, SelectEvent> = match picture {
        ChoicePicture::Image(handle) => image(handle)
            .width(CHOICE_PICTURE)
            .height(CHOICE_PICTURE)
            .content_fit(iced::ContentFit::Cover)
            .border_radius(crate::theme::view_corner(CHOICE_PICTURE / 2.0))
            .opacity(alpha)
            .into(),
        ChoicePicture::Acronym(letters) => {
            let length = letters.chars().count().clamp(1, ACRONYM_SIZES.len());
            let size = ACRONYM_SIZES[length - 1] / ACRONYM_REFERENCE_ICON * CHOICE_PICTURE;
            container(
                text(letters)
                    .size(size)
                    .line_height(Pixels(size))
                    .font(FONT_SANS_MEDIUM)
                    .align_x(Center)
                    .align_y(Center)
                    .color(Color::WHITE.scale_alpha(alpha)),
            )
            .center(CHOICE_PICTURE)
            .clip(true)
            .style(move |theme: &Theme| {
                let colors = theme.colors();
                container::Style {
                    background: Some(
                        mix(
                            palette::ACRONYM_DISC_DARK,
                            colors.background_header_secondary,
                            20.0,
                        )
                        .scale_alpha(alpha)
                        .into(),
                    ),
                    border: border::rounded(CHOICE_PICTURE / 2.0)
                        .width(1)
                        .color(colors.background_modifier_accent.scale_alpha(alpha)),
                    ..container::Style::default()
                }
            })
            .into()
        }
    };
    container(content)
        .id(iced::widget::Id::new(CHOICE_PICTURE_ID))
        .width(CHOICE_PICTURE)
        .height(CHOICE_PICTURE)
        .into()
}

/// The select's open list: the entries matching `query`, `width` wide.
fn select_list<'a, T: 'a>(
    choices: &[Choice<T>],
    query: &str,
    width: f32,
) -> Element<'a, SelectEvent> {
    let query = query.trim().to_lowercase();
    let mut rows = Column::new().spacing(2).padding(4);
    let mut any = false;
    for (index, choice) in choices.iter().enumerate() {
        if !choice.matches(&query) {
            continue;
        }
        any = true;
        let disabled = choice.disabled;
        let pictured = choice.picture.is_some();
        let label = text(choice.label.clone())
            .size(if pictured {
                CHOICE_PICTURE_LABEL_SIZE
            } else {
                BODY_SIZE
            })
            .line_height(Pixels(20.0))
            .width(Fill);
        let mut entry = button(
            row![]
                .push(choice.icon.clone().map(|icon| choice_icon(icon, 1.0)))
                .push(
                    choice
                        .picture
                        .clone()
                        .map(|picture| choice_picture(picture, 1.0)),
                )
                .push(label)
                .spacing(if pictured {
                    CHOICE_PICTURE_GAP
                } else {
                    CHOICE_ICON_GAP
                })
                .align_y(Center),
        )
        .width(Fill)
        .height(SELECT_ROW_HEIGHT)
        .padding(if pictured {
            Padding::from([CHOICE_PICTURE_ROW_PADDING, 8.0])
        } else {
            Padding::from([8, 8])
        })
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            button::Style {
                background: match status {
                    button::Status::Hovered | button::Status::Pressed => {
                        Some(colors.background_modifier_hover.into())
                    }
                    _ => None,
                },
                text_color: if disabled {
                    colors.text_tertiary_muted
                } else {
                    colors.text_primary
                },
                border: border::rounded(4),
                ..button::Style::default()
            }
        });
        if !disabled {
            entry = entry.on_press(SelectEvent::Pick(index));
        }
        rows = rows.push(entry);
    }
    if !any {
        rows = rows.push(
            container(
                text(NO_RESULTS)
                    .size(BODY_SIZE)
                    .style(palette::text::secondary),
            )
            .padding([8, 8]),
        );
    }
    container(scrollable(rows).height(iced::Shrink))
        .width(width)
        .max_height(SELECT_LIST_MAX_HEIGHT)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                border: border::rounded(RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}
