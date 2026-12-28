//! Settings → Themes, "Custom theme" (Settings spec D8): import a CSS file, turn it on and off,
//! choose the files that stand in for its pictures, and read which of its rules are drawn.
//!
//! ```text
//! Custom theme
//! My theme                                    [on]
//! [Import another CSS file…] [Remove]
//! Wallpaper picture  [Download] [Choose picture…]
//! Fonts                     [Choose font files…]
//! Theme options
//! Square Avatars                              [on]
//! Panel margin                      ──o────  10px
//! 120 drawn · 14 drawn approximately · …
//! Show details
//! ```
//!
//! The page only draws [`Model`]; [`crate::user_theme::UserTheme`] owns the theme and answers
//! every [`Message`].

use std::ops::RangeInclusive;
use std::sync::Arc;

use flaxative_core::theme_css::{Coverage, OptionValue, Status};
use flaxative_core::voice::SoundBytes;
use iced::widget::{Column, column, container, row, slider as iced_slider, text, toggler};
use iced::{Center, Fill, Right, border};

use super::notifications::form_row;
use super::{Choice, body_text, dropdown, section};
use crate::Element;
use crate::files::FileError;
use crate::theme::user_fonts::InUse;
use crate::theme::{DARK, Theme, palette};
use crate::user_theme::{DownloadError, NotShown, Without};
use crate::widgets::form::section_with_action;
use crate::widgets::wallpaper::{Backdrop, Layer};
use crate::widgets::{button, slider};

pub const TITLE: &str = "Custom theme";
pub const DESCRIPTION: &str = "Use a CSS theme made for Fluxer. It stays on this device, and \
                               what it links to on the web is downloaded only when you ask.";
pub const NO_THEME: &str = "No theme imported.";
pub const IMPORT: &str = "Import CSS file…";
pub const IMPORT_ANOTHER: &str = "Import another CSS file…";
pub const REMOVE: &str = "Remove";
pub const CHOOSE_PICTURE: &str = "Choose picture…";
pub const DOWNLOAD: &str = "Download";
pub const CLEAR: &str = "Clear";
pub const NOT_ASKED_FOR: &str =
    flaxative_core::product_text!("", " was started with --no-custom-theme, so the theme is not used until the next start.");
pub const CRASHED: &str = flaxative_core::product_text!("", " did not finish starting with the theme last time, so the theme \
                           is not used until the next start. Turn it off here if it happens again.");
const PICTURE_ELSEWHERE: &str =
    "Choose a local file. Web downloads require an HTTPS address and a click on Download.";
const PICTURE_CHOSEN: &str = "Shown from a copy on this device.";
const PICTURE_FAILED: &str = flaxative_core::product_text!("The file is not a picture ", " can show.");
const PICTURE_CHECKED: &str = "Opening the new file…";
const FONTS: &str = "Fonts";
pub const CHOOSE_FONTS: &str = "Choose font files…";
pub const OPTIONS: &str = "Theme options";
const OPTIONS_DESCRIPTION: &str = "What the theme lets you set. The theme's file stays as it is.";
pub const RESET_OPTIONS: &str = "Reset theme options";
const SHOW_DETAILS: &str = "Show details";
const HIDE_DETAILS: &str = "Hide details";

const SLIDER_WIDTH: f32 = 200.0;
const VALUE_WIDTH: f32 = 64.0;
const DROPDOWN_WIDTH: f32 = 200.0;

/// The most lines the details show for one status.
const MAX_LINES: usize = 100;
/// The most characters of one of them.
const MAX_LINE: usize = 160;

/// Never include signed links in diagnostics or persisted settings.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Address(pub String);

impl std::fmt::Debug for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[private wallpaper address]")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    AddressChanged(Address),
    Import,
    /// The name and contents of the CSS file picked; `None` when none was.
    Read(Option<(String, Result<SoundBytes, FileError>)>),
    Enable(bool),
    SelectPreset(bool),
    Remove,
    ChoosePicture(Layer),
    PictureRead(Layer, Option<Result<SoundBytes, FileError>>),
    ForgetPicture(Layer),
    /// Copy the picture from the address the theme links to.
    Download(Layer),
    /// The answer of the download `number`.
    Downloaded {
        layer: Layer,
        number: u32,
        read: Result<SoundBytes, DownloadError>,
    },
    /// A picture was prepared, or could not be. `version` names the request it answers.
    Prepared {
        layer: Layer,
        version: u32,
        backdrop: Result<Backdrop, NotShown>,
    },
    /// The player refused the kept video a moment ago.
    Retry,
    ChooseFonts,
    /// The contents of the font files picked; empty when none was.
    FontsRead(Vec<Result<SoundBytes, FileError>>),
    ForgetFonts,
    /// Set an option of the theme to `css`.
    SetOption {
        name: String,
        css: String,
    },
    /// The slider of an option is held at `css`.
    SlideOption {
        name: String,
        css: String,
    },
    /// The slider was let go.
    SlidOption,
    /// Go back to the values in the theme's file.
    ResetOptions,
    SidebarResized(u16),
    /// Remember the dragged voice chat width in the current theme.
    VoiceChatResized(u16),
    ToggleReport,
    /// The window has had another size for a moment.
    Resized,
    /// The result of the particular save currently running.
    Saved {
        version: u64,
        result: Result<(), FileError>,
    },
}

/// What the section shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    /// The imported theme's name.
    pub name: Option<String>,
    pub enabled: bool,
    pub preset: bool,
    pub has_import: bool,
    pub address: Address,
    /// Why the client was started without the theme it has, if it was.
    pub without: Option<Without>,
    /// Something is saved: a theme, or what is left of one that cannot be read.
    pub removable: bool,
    pub problem: Option<String>,
    /// One for each picture the theme shows.
    pub pictures: Vec<Picture>,
    /// `None` while no theme is worn.
    pub fonts: Option<Fonts>,
    /// The options of the theme worn that change something here.
    pub settings: Vec<Setting>,
    /// The user set some of them.
    pub settings_changed: bool,
    pub sidebar_width: Option<u16>,
    pub voice_chat_width: Option<u16>,
    pub report: Option<Arc<Report>>,
    pub report_open: bool,
}

/// An option of the theme as it is set.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    /// The custom property.
    pub name: String,
    pub value: OptionValue,
    /// What its slider offers, and the step.
    pub range: Option<(RangeInclusive<f32>, f32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fonts {
    /// The user chose font files.
    pub chosen: bool,
    pub in_use: InUse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub layer: Layer,
    pub file: PictureFile,
    /// Where the theme's own picture can be downloaded from.
    pub host: Option<String>,
    pub downloading: bool,
    /// A new file is being opened. The one before stays until it turns out to be usable.
    pub checking: bool,
}

impl Picture {
    const fn offers_download(&self) -> bool {
        self.host.is_some() && !self.downloading && !self.checking
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureFile {
    Missing,
    Chosen,
    Unreadable,
}

/// Which declarations of the theme the client draws.
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    groups: Vec<Group>,
}

#[derive(Debug, PartialEq, Eq)]
struct Group {
    status: Status,
    count: usize,
    /// The first [`MAX_LINES`].
    lines: Vec<String>,
}

impl Report {
    #[must_use]
    pub fn new(coverage: &Coverage) -> Self {
        let groups = Status::ALL.into_iter().filter_map(|status| {
            let count = coverage.count(status);
            let entries = coverage.entries.iter();
            let lines = entries
                .filter(|entry| entry.status == status)
                .take(MAX_LINES)
                .map(|entry| line(entry.reason, &entry.rule, &entry.declaration))
                .collect();
            (count > 0).then_some(Group {
                status,
                count,
                lines,
            })
        });
        Self {
            groups: groups.collect(),
        }
    }

    fn summary(&self) -> String {
        let groups = self.groups.iter();
        groups
            .map(|group| format!("{} {}", group.count, label(group.status)))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

fn line(reason: &str, rule: &str, declaration: &str) -> String {
    let mut line = match (reason, declaration) {
        ("", "") => rule.to_owned(),
        ("", declaration) => format!("{rule} {{ {declaration} }}"),
        (reason, "") => format!("{rule}: {reason}"),
        (reason, declaration) => format!("{rule} {{ {declaration} }}: {reason}"),
    };
    if let Some((end, _)) = line.char_indices().nth(MAX_LINE) {
        line.truncate(end);
        line.push('…');
    }
    line
}

const fn label(status: Status) -> &'static str {
    match status {
        Status::Applied => "drawn",
        Status::Approximated => "drawn approximately",
        Status::Inactive => "off by the theme's own conditions",
        Status::NoCounterpart => "for parts not drawn from themes",
        Status::Unsupported => "not supported",
        Status::Invalid => "not valid",
    }
}

const fn picture_label(layer: Layer) -> &'static str {
    match layer {
        Layer::Wallpaper => "Wallpaper · image, animated GIF or video",
        Layer::Overlay => "Texture over the wallpaper",
    }
}

pub fn view<'a>(model: &Model) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let mut content: Column<'a, Message, Theme> = column![].spacing(spacing.s4);
    if model.without.is_none() && (!model.removable || model.name.is_some()) {
        let selected = model.preset && model.enabled;
        let preset_label = if selected {
            format!("{} ✓", crate::user_theme::PRESET_NAME)
        } else {
            crate::user_theme::PRESET_NAME.to_owned()
        };
        let glass = button::secondary_fit(&preset_label)
        .on_press(if selected {
            Message::Enable(false)
        } else {
            Message::SelectPreset(true)
        });
        let imported = model
            .name
            .as_ref()
            .filter(|_| model.has_import)
            .map(|name| {
                let caption = short_action_name(name);
                button::secondary_fit(&caption).on_press(Message::SelectPreset(false))
            });
        content = content.push(
            row![glass]
                .push(imported)
                .spacing(spacing.s2)
                .wrap()
                .vertical_spacing(spacing.s2),
        );
    }
    if let Some(name) = &model.name {
        let switch = toggler(model.enabled)
            .size(20)
            .on_toggle(Message::Enable)
            .style(palette::toggler::form);
        content = content.push(form_row(
            if model.preset { crate::user_theme::PRESET_NAME } else { name },
            None,
            switch.into(),
        ));
    } else if !model.removable && model.without.is_some() {
        content = content.push(body_text(NO_THEME));
    }
    if let Some(why) = model.without {
        content = content.push(body_text(match why {
            Without::Asked => NOT_ASKED_FOR,
            Without::Crashed => CRASHED,
        }));
    }
    if let Some(problem) = &model.problem {
        content = content.push(body_text(problem));
    }

    // An import keeps the pictures and fonts there are, which were not read then.
    let import = model.without.is_none().then(|| {
        let imported = model.name.is_some();
        button::secondary_fit(if imported { IMPORT_ANOTHER } else { IMPORT })
            .on_press(Message::Import)
    });
    let remove = (model.removable && (!model.preset || !model.has_import)).then(|| {
        button::primary(REMOVE)
            .on_press(Message::Remove)
            .style(palette::button::danger)
    });
    let buttons = row![]
        .push(import)
        .push(remove)
        .spacing(spacing.s2)
        .align_y(Center);
    content = content.push(buttons.wrap().vertical_spacing(spacing.s2));

    for picture in &model.pictures {
        if picture.layer == Layer::Wallpaper {
            let mut input = iced::widget::text_input(
                "Paste an HTTPS wallpaper URL or leave blank for the theme",
                &model.address.0,
            )
            .padding(10)
            .size(14);
            if !picture.downloading {
                input = input.on_input(|value| Message::AddressChanged(Address(value)));
            }
            content = content.push(input);
            if !model.address.0.trim().is_empty() && picture.host.is_none() {
                content = content.push(body_text(
                    "Use an HTTPS domain with no credentials or custom port.",
                ));
            }
        }
        content = content.push(picture_row(picture));
    }
    if let Some(fonts) = &model.fonts {
        content = content.push(fonts_row(fonts));
    }
    if !model.settings.is_empty() || model.settings_changed {
        let rows = Column::with_children(model.settings.iter().map(setting_row));
        let reset = model
            .settings_changed
            .then(|| slider::reset_button(Message::ResetOptions, RESET_OPTIONS));
        content = content.push(section_with_action(
            OPTIONS,
            Some(OPTIONS_DESCRIPTION),
            reset,
            Some(rows.into()),
        ));
    }
    if let Some(report) = &model.report {
        content = content.push(report_view(report, model.report_open));
    }
    section(TITLE, Some(DESCRIPTION), Some(content.into()))
}

/// Wherever "Download" is offered, this says where from, what for and what the server learns.
fn picture_text(picture: &Picture) -> String {
    match (&picture.host, picture.file) {
        _ if picture.checking => PICTURE_CHECKED.to_owned(),
        (Some(host), _) if picture.downloading => format!("Downloading from {host}…"),
        (Some(host), PictureFile::Missing) => format!(
            "The theme's picture is at {host}. Download it, which shows {host} your IP address, \
             or choose a file."
        ),
        (Some(host), PictureFile::Chosen) => format!(
            "{PICTURE_CHOSEN} Download replaces it with the theme's picture at {host}, which \
             shows {host} your IP address."
        ),
        (Some(host), PictureFile::Unreadable) => format!(
            "{PICTURE_FAILED} Download replaces it with the theme's picture at {host}, which \
             shows {host} your IP address."
        ),
        (None, PictureFile::Missing) => PICTURE_ELSEWHERE.to_owned(),
        (None, PictureFile::Chosen) => PICTURE_CHOSEN.to_owned(),
        (None, PictureFile::Unreadable) => PICTURE_FAILED.to_owned(),
    }
}

fn picture_row<'a>(picture: &Picture) -> Element<'a, Message> {
    let layer = picture.layer;
    let description = picture_text(picture);
    let download = picture
        .offers_download()
        .then(|| button::secondary_fit(DOWNLOAD).on_press(Message::Download(layer)));
    let clear = (picture.file != PictureFile::Missing)
        .then(|| button::secondary_fit(CLEAR).on_press(Message::ForgetPicture(layer)));
    let buttons = row![]
        .push(download)
        .push(
            button::secondary_fit(if layer == Layer::Wallpaper {
                "Choose wallpaper…"
            } else {
                CHOOSE_PICTURE
            })
            .on_press(Message::ChoosePicture(layer)),
        )
        .push(clear)
        .spacing(DARK.spacing.s2);
    asset_card(
        picture_label(layer),
        &description,
        buttons.wrap().vertical_spacing(DARK.spacing.s2).into(),
    )
}

fn fonts_row<'a>(fonts: &Fonts) -> Element<'a, Message> {
    let clear = fonts
        .chosen
        .then(|| button::secondary_fit(CLEAR).on_press(Message::ForgetFonts));
    let buttons = row![button::secondary_fit(CHOOSE_FONTS).on_press(Message::ChooseFonts)]
        .push(clear)
        .spacing(DARK.spacing.s2);
    asset_card(
        FONTS,
        &describe(&fonts.in_use),
        buttons.wrap().vertical_spacing(DARK.spacing.s2).into(),
    )
}

/// Media actions take their own row, not the space needed by the label and disclosure text.
fn asset_card<'a>(
    title: &str,
    description: &str,
    actions: Element<'a, Message>,
) -> Element<'a, Message> {
    let title = text(title.to_owned())
        .size(14)
        .font(crate::theme::fonts::FONT_SANS_SEMIBOLD);
    container(
        column![title, body_text(description), actions]
            .spacing(DARK.spacing.s2)
            .width(Fill),
    )
    .width(Fill)
    .padding(DARK.spacing.s3)
    .style(|theme: &Theme| container::Style {
        border: border::rounded(8.0)
            .width(1.0)
            .color(theme.colors().background_modifier_accent),
        ..container::Style::default()
    })
    .into()
}

fn short_action_name(name: &str) -> String {
    let mut chars = name.chars();
    let mut label: String = chars.by_ref().take(32).collect();
    if chars.next().is_some() {
        label.push('…');
    }
    label
}

fn setting_row<'a>(setting: &Setting) -> Element<'a, Message> {
    let name = setting.name.clone();
    let control = match (&setting.value, &setting.range) {
        (OptionValue::Number { number, unit }, Some((range, step))) => {
            let unit = unit.clone();
            let rail = iced_slider(range.clone(), *number, move |number| Message::SlideOption {
                name: name.clone(),
                css: OptionValue::Number {
                    // Steps add up to 0.15000001.
                    number: (number * 1000.0).round() / 1000.0,
                    unit: unit.clone(),
                }
                .to_string(),
            })
            .step(*step)
            .on_release(Message::SlidOption)
            .width(SLIDER_WIDTH);
            let value = container(body_text(&setting.value.to_string()))
                .width(VALUE_WIDTH)
                .align_x(Right);
            row![rail, value]
                .spacing(DARK.spacing.s3)
                .align_y(Center)
                .into()
        }
        (OptionValue::Choice { chosen, words }, _)
            if words.len() == 2 && words.iter().all(|word| word == "on" || word == "off") =>
        {
            toggler(chosen == "on")
                .size(20)
                .on_toggle(move |on| Message::SetOption {
                    name: name.clone(),
                    css: if on { "on" } else { "off" }.to_owned(),
                })
                .style(palette::toggler::form)
                .into()
        }
        (OptionValue::Choice { chosen, words }, _) => {
            let words = words.iter().map(|word| Choice::new(word.clone(), word));
            let words: Vec<_> = words.collect();
            dropdown(&words, chosen, DROPDOWN_WIDTH, move |css| {
                Message::SetOption {
                    name: name.clone(),
                    css,
                }
            })
        }
        (OptionValue::Number { .. }, None) => body_text(&setting.value.to_string()),
    };
    form_row(&readable(&setting.name), None, control)
}

/// `--SquareAvatars` and `--panel-margin` as words: "Square Avatars", "Panel margin".
fn readable(name: &str) -> String {
    let mut words = String::with_capacity(name.len());
    let mut after_small = false;
    for letter in name.trim_start_matches('-').chars() {
        if words.is_empty() {
            words.extend(letter.to_uppercase());
        } else if matches!(letter, '-' | '_') {
            if !words.ends_with(' ') {
                words.push(' ');
            }
        } else {
            if after_small && letter.is_uppercase() {
                words.push(' ');
            }
            words.push(letter);
        }
        after_small = letter.is_lowercase();
    }
    words
}

fn describe(in_use: &InUse) -> String {
    let InUse {
        sans,
        mono,
        missing,
    } = in_use;
    let own = match (sans, mono) {
        (Some(sans), Some(mono)) => format!("Text is in {sans}, code in {mono}."),
        (Some(sans), None) => format!("Text is in {sans}."),
        (None, Some(mono)) => format!("Code is in {mono}."),
        (None, None) => String::new(),
    };
    match missing {
        Some(name) => {
            let hint = format!(
                "The theme's font, {name}, is not on this device. Choose its TrueType or OpenType \
                 files to use it."
            );
            [own, hint].join(" ").trim_start().to_owned()
        }
        None if own.is_empty() => {
            flaxative_core::product_text!("TrueType or OpenType files to use instead of ", "'s own fonts.").to_owned()
        }
        None => own,
    }
}

fn report_view<'a>(report: &Report, open: bool) -> Element<'a, Message> {
    let toggle = if open { HIDE_DETAILS } else { SHOW_DETAILS };
    let mut content: Column<'a, Message, Theme> = column![
        body_text(&report.summary()),
        button::link(toggle).on_press(Message::ToggleReport),
    ]
    .spacing(DARK.spacing.s2);
    if open {
        for group in &report.groups {
            let title = format!("{} {}", group.count, label(group.status));
            let lines = group.lines.iter().map(|line| body_text(line));
            let mut lines = Column::with_children(lines).spacing(DARK.spacing.s1);
            let hidden = group.count.saturating_sub(group.lines.len());
            if hidden > 0 {
                lines = lines.push(body_text(&format!("and {hidden} more")));
            }
            content = content.push(section(&title, None, Some(lines.into())));
        }
    }
    content.into()
}

#[cfg(test)]
mod tests {
    use flaxative_core::theme_css::Issue;

    use super::*;

    fn issue(status: Status, rule: &str, declaration: &str, reason: &'static str) -> Issue {
        Issue {
            rule: rule.to_owned(),
            declaration: declaration.to_owned(),
            status,
            reason,
        }
    }

    #[test]
    fn a_download_is_never_offered_without_saying_where_from() {
        use PictureFile::{Chosen, Missing, Unreadable};
        for file in [Missing, Chosen, Unreadable] {
            for state in 0..8 {
                let picture = Picture {
                    layer: Layer::Wallpaper,
                    file,
                    host: (state & 1 != 0).then(|| "a.example".to_owned()),
                    downloading: state & 2 != 0,
                    checking: state & 4 != 0,
                };
                let text = picture_text(&picture);
                if picture.offers_download() {
                    assert!(text.contains("at a.example"), "{text}");
                    assert!(text.contains("shows a.example your IP address"), "{text}");
                    assert_eq!(text.contains("replaces"), file != Missing, "{text}");
                } else {
                    assert!(!text.contains("IP address"), "{text}");
                }
            }
        }
    }

    #[test]
    fn an_option_is_named_in_words() {
        assert_eq!(readable("--SquareAvatars"), "Square Avatars");
        assert_eq!(readable("--panel-margin"), "Panel margin");
        assert_eq!(readable("--Serverlist-Alignment"), "Serverlist Alignment");
        assert_eq!(readable("--UI__scale"), "UI scale");
        assert_eq!(readable("--"), "");
    }

    #[test]
    fn a_report_counts_everything_and_keeps_the_first_lines() {
        let mut entries = vec![
            issue(Status::Applied, "body", "color: red", ""),
            issue(Status::Unsupported, "@page", "", "no such rule"),
            issue(Status::Unsupported, "p", "float: left", "not drawn"),
        ];
        entries.extend((0..250).map(|_| issue(Status::Invalid, &"é".repeat(400), "", "")));
        let report = Report::new(&Coverage { entries });
        assert_eq!(
            report.summary(),
            "1 drawn · 2 not supported · 250 not valid"
        );
        assert_eq!(report.groups[0].lines, ["body { color: red }"]);
        assert_eq!(
            report.groups[1].lines,
            ["@page: no such rule", "p { float: left }: not drawn"]
        );
        let invalid = &report.groups[2].lines;
        assert_eq!(invalid.len(), MAX_LINES);
        assert_eq!(invalid[0].chars().count(), MAX_LINE + 1);
    }
}
