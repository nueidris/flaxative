//! "Add a game" (Game activity plan, Task 13; spec §7), opened from Settings → Privacy &
//! safety → Game activity: the running programs the detector can name locally
//! (`app.machine.games.candidates`, newest first, asked for with `GamesAction::OpenAddDialog`), a box
//! that filters them, and the name to show, prefilled with the picked program's name
//! without its extension. "Add" sends `GamesAction::Add`; closing sends
//! `GamesAction::CloseAddDialog`, which drops the candidates: they are shown only here and
//! never kept (spec §9.2). There is no original to copy; the strings are new.
//!
//! The dialog is open while the store says so (`app.machine.games.add_dialog_open`); what is typed
//! and picked is this view's ([`Form`]). Nothing here names a program or a game in a
//! `Debug`.

use std::fmt;

use flaxative_core::games::{AddedGame, GamesAction};
use flaxative_core::{App, UserAction};
use iced::widget::text::Wrapping;
use iced::widget::{Column, button as iced_button, column, container, scrollable, text};
use iced::{Fill, Padding, Pixels, border};

use crate::Element;
use crate::theme::Theme;
use crate::widgets::{button, modal, text_input};

/// The modal's title.
pub const TITLE: &str = "Add a game";
/// What it says above the list.
pub const DESCRIPTION: &str =
    flaxative_core::product_text!("Pick a program that is running now. ", " shows it as a game whenever it runs.");
/// The filter box's placeholder.
pub const FILTER_PLACEHOLDER: &str = "Search running programs";
/// The name field's label.
pub const NAME_LABEL: &str = "Name to show";
/// The name field's placeholder.
pub const NAME_PLACEHOLDER: &str = "The game's name";
/// The list without any program.
pub const NO_PROGRAMS: &str = "No running programs to add.";
/// The list when the filter matches none.
pub const NO_MATCH: &str = "No running program matches.";
/// The footer's buttons.
pub const ADD: &str = "Add";
pub const CANCEL: &str = "Cancel";

/// The list's height: about six programs, then it scrolls.
const LIST_HEIGHT: f32 = 216.0;
/// A program's row.
const ROW_HEIGHT: f32 = 36.0;
const ROW_PADDING: Padding = Padding {
    top: 8.0,
    right: 12.0,
    bottom: 8.0,
    left: 12.0,
};
const ROW_RADIUS: f32 = 6.0;
const ROW_SIZE: f32 = 14.0;
const ROW_LINE_HEIGHT: f32 = 20.0;
/// The gaps between the description, the filter, the list and the name.
const GAP: f32 = 12.0;

/// What is typed and picked in the dialog. Its `Debug` names nothing.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Form {
    /// The filter box.
    pub filter: String,
    /// The program picked, as the detector names it.
    pub picked: Option<String>,
    /// The name to show.
    pub name: String,
}

impl fmt::Debug for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Form")
            .field("picked", &self.picked.is_some())
            .finish_non_exhaustive()
    }
}

/// A program of the list. Its `Debug` names nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct CandidateRow {
    pub exe: String,
    pub picked: bool,
}

impl fmt::Debug for CandidateRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CandidateRow")
            .field("picked", &self.picked)
            .finish_non_exhaustive()
    }
}

/// What the dialog shows. Its `Debug` names nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct AddGameModel {
    pub filter: String,
    /// The programs that match the filter, newest first.
    pub rows: Vec<CandidateRow>,
    /// What the list says when it is empty.
    pub empty: Option<&'static str>,
    /// The name to show.
    pub name: String,
    /// "Add" can be pressed: a program is picked and the name is not blank.
    pub add_enabled: bool,
}

impl fmt::Debug for AddGameModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AddGameModel")
            .field("rows", &self.rows.len())
            .field("empty", &self.empty)
            .field("add_enabled", &self.add_enabled)
            .finish_non_exhaustive()
    }
}

/// What the user did in the dialog. Its `Debug` names nothing.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    /// The filter box.
    Filter(String),
    /// A program of the list was clicked.
    Pick(String),
    /// The name field.
    Name(String),
    /// "Add", or Enter in the name field.
    Add,
    /// "Cancel", the X, Escape, the backdrop.
    Close,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Filter(_) => "Filter(..)",
            Self::Pick(_) => "Pick(..)",
            Self::Name(_) => "Name(..)",
            Self::Add => "Add",
            Self::Close => "Close",
        })
    }
}

/// The name to show for a program: its file name without the directory and the last
/// extension (`Quest.exe` → `Quest`, `quest-game.x86_64` → `quest-game`); a name that is
/// only an extension (`.hidden`) stays whole.
#[must_use]
pub fn name_from_exe(exe: &str) -> String {
    let file = exe.rsplit(['/', '\\']).next().unwrap_or(exe);
    match file.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_owned(),
        _ => file.to_owned(),
    }
}

/// The candidates that match `filter` (ignoring case and the spaces around it), one per
/// program name ignoring case, in the store's order (newest first).
fn matching<'a>(app: &'a App, filter: &str) -> Vec<&'a str> {
    let filter = filter.trim().to_lowercase();
    let mut seen: Vec<String> = Vec::new();
    let mut rows = Vec::new();
    for candidate in &app.machine.games.candidates {
        let lower = candidate.exe.to_lowercase();
        if candidate.exe.trim().is_empty() || seen.contains(&lower) {
            continue;
        }
        if lower.contains(&filter) {
            rows.push(candidate.exe.as_str());
        }
        seen.push(lower);
    }
    rows
}

/// What the dialog of `form` shows, while the store has it open.
#[must_use]
pub fn model(app: &App, form: &Form) -> Option<AddGameModel> {
    if !app.machine.games.add_dialog_open {
        return None;
    }
    let rows: Vec<CandidateRow> = matching(app, &form.filter)
        .into_iter()
        .map(|exe| CandidateRow {
            exe: exe.to_owned(),
            picked: form.picked.as_deref() == Some(exe),
        })
        .collect();
    let empty = rows
        .is_empty()
        .then_some(if app.machine.games.candidates.is_empty() {
            NO_PROGRAMS
        } else {
            NO_MATCH
        });
    Some(AddGameModel {
        filter: form.filter.clone(),
        rows,
        empty,
        name: form.name.clone(),
        add_enabled: chosen(form).is_some(),
    })
}

/// The game "Add" would add.
fn chosen(form: &Form) -> Option<AddedGame> {
    AddedGame::new(form.picked.as_deref()?, &form.name)
}

/// Applies `message` to the dialog and says what the store is told: "Add" the game, or
/// closing drops the candidates. Either resets the form.
pub fn update(form: &mut Form, message: Message, app: &App) -> Option<UserAction> {
    if !app.machine.games.add_dialog_open {
        *form = Form::default();
        return None;
    }
    match message {
        Message::Filter(filter) => {
            form.filter = filter;
            None
        }
        Message::Pick(exe) => {
            if !app
                .machine
                .games
                .candidates
                .iter()
                .any(|known| known.exe == exe)
            {
                return None;
            }
            form.name = name_from_exe(&exe);
            form.picked = Some(exe);
            None
        }
        Message::Name(name) => {
            form.name = name;
            None
        }
        Message::Add => {
            let game = chosen(form)?;
            *form = Form::default();
            Some(UserAction::Games(GamesAction::Add(game)))
        }
        Message::Close => {
            *form = Form::default();
            Some(UserAction::Games(GamesAction::CloseAddDialog))
        }
    }
}

/// `base` with the dialog of `model` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &AddGameModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, view(model).map(wrap), close)
}

/// The card: the description, the filter, the list, the name, "Cancel" and "Add".
pub fn view<'a>(model: &AddGameModel) -> Element<'a, Message> {
    let filter = text_input::input(FILTER_PLACEHOLDER, &model.filter).on_input(Message::Filter);
    let list: Element<'a, Message> = match model.empty {
        Some(empty) => container(
            text(empty)
                .size(ROW_SIZE)
                .line_height(Pixels(ROW_LINE_HEIGHT))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        )
        .center(Fill)
        .into(),
        None => {
            scrollable(Column::with_children(model.rows.iter().map(candidate_row)).spacing(2.0))
                .height(Fill)
                .into()
        }
    };
    let list = container(list)
        .width(Fill)
        .height(LIST_HEIGHT)
        .padding(4.0)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_primary.into()),
                border: border::rounded(ROW_RADIUS + 2.0)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        });
    let name = text_input::input(NAME_PLACEHOLDER, &model.name)
        .on_input(Message::Name)
        .on_submit(Message::Add);
    let content = column![
        modal::description(DESCRIPTION.to_owned()),
        filter,
        list,
        text_input::field(NAME_LABEL, name, None),
    ]
    .spacing(GAP);
    modal::card(
        TITLE,
        Some(Message::Close),
        content.into(),
        vec![
            button::secondary(CANCEL).on_press(Message::Close).into(),
            button::primary(ADD)
                .on_press_maybe(model.add_enabled.then_some(Message::Add))
                .into(),
        ],
        modal::SMALL,
    )
}

/// A program of the list: its name, highlighted while picked or hovered.
fn candidate_row<'a>(row: &CandidateRow) -> Element<'a, Message> {
    let picked = row.picked;
    iced_button(
        text(row.exe.clone())
            .size(ROW_SIZE)
            .line_height(Pixels(ROW_LINE_HEIGHT))
            .wrapping(Wrapping::None),
    )
    .width(Fill)
    .height(ROW_HEIGHT)
    .padding(ROW_PADDING)
    .on_press(Message::Pick(row.exe.clone()))
    .style(move |theme: &Theme, status| {
        let colors = theme.colors();
        let hovered = matches!(
            status,
            iced_button::Status::Hovered | iced_button::Status::Pressed
        );
        iced_button::Style {
            background: if picked {
                Some(colors.background_modifier_selected.into())
            } else {
                hovered.then(|| colors.background_modifier_hover.into())
            },
            text_color: colors.text_primary,
            border: border::rounded(ROW_RADIUS),
            ..iced_button::Style::default()
        }
    })
    .into()
}
