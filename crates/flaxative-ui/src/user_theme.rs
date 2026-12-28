//! The user's own CSS theme on this device: importing, saving and wearing it.
//!
//! [`UserTheme`] owns the [`Skin`] the window wears. The shell calls [`UserTheme::follow`]
//! whenever the base theme may have changed, passes it the messages of Settings → Themes, and
//! runs the tasks of [`UserTheme::update`] and [`UserTheme::prepare_pictures`].
//!
//! A picture the theme links to is shown from a file on this device: one the user chooses, or
//! a copy of the linked one. A press of "Download" is the only thing that makes a request, for
//! that one address ([`Downloads`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use flaxative_core::settings::local::AppFontKind;
use flaxative_core::theme_css::{self, MAX_SOURCE, Part, States, ThemeCssError, ThemeOption};
use flaxative_core::voice::SoundBytes;
use iced::advanced::graphics::text::cosmic_text::fontdb::FaceInfo;
use iced::futures::future::BoxFuture;
use iced::{Size, Task};
use url::Url;

use crate::app::{later, off_thread};
use crate::files::{Dialogs, FileError, FileFilter, SoundFileReader};
use crate::screens::main::banner_upload::IMAGE_FILTER;
use crate::screens::settings::custom_theme::{
    Address, Fonts, Message, Model, Picture, PictureFile, Report, Setting,
};
use crate::theme::user_fonts::{self, InUse};
use crate::theme::{Skin, Theme};
use crate::widgets::wallpaper::{self, Backdrop, Layer, Look};

const CSS_FILTER: FileFilter = FileFilter {
    name: "CSS",
    extensions: &["css"],
};
const WALLPAPER_FILTER: FileFilter = FileFilter {
    name: "Pictures and videos",
    extensions: &[
        "png", "apng", "jpg", "jpeg", "webp", "gif", "mp4", "webm", "mov", "mkv",
    ],
};
const FONT_FILTER: FileFilter = FileFilter {
    name: "Fonts",
    extensions: &["ttf", "otf", "ttc", "otc"],
};

/// How long after a resize the theme is compiled for the new size.
const RESIZE_PAUSE: Duration = Duration::from_millis(120);
/// How long after the player refused the kept video it is asked for again.
const BUSY_PAUSE: Duration = Duration::from_secs(1);

const TOO_MANY_WAIT: &str =
    "The video was not opened: too many others are waiting. Try again in a moment.";
const NOT_RUNNING: &str = "The video was not opened: the player is not running.";

/// The built-in, asset-free preset. No distributor sidecar or local CSS file is needed.
pub const PRESET_NAME: &str = "Luna's Theme";
const PRESET_CSS: &str = include_str!("theme/crystal_glass.css");

/// What is kept of a theme besides its files.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct About {
    pub name: String,
    pub enabled: bool,
    /// The [options](theme_css::Theme::options) the user set, as CSS by the name of the custom
    /// property.
    pub options: BTreeMap<String, String>,
    /// One dragged width for both lists, independent of the unthemed preference.
    pub sidebar_width: Option<u16>,
    /// The server voice chat's manual width, independently of navigation.
    pub voice_chat_width: Option<u16>,
    /// Selecting the built-in slot leaves the imported stylesheet intact.
    pub preset: bool,
}

/// The theme as it is kept on disk.
#[derive(Clone, PartialEq, Eq)]
pub struct SavedTheme {
    pub about: About,
    pub css: Arc<str>,
    /// The picture files the user chose, in the order of [`Layer::ALL`].
    pub pictures: [Option<SoundBytes>; 2],
    /// The font files the user chose, at most [`user_fonts::MAX_FILES`].
    pub fonts: Vec<SoundBytes>,
}

impl SavedTheme {
    /// A fresh profile's preset, kept in the existing theme manifest. The user may disable
    /// it, import another theme or remove it; none of those choices are undone on restart.
    #[must_use]
    pub fn built_in() -> Self {
        Self {
            about: About {
                name: PRESET_NAME.into(),
                enabled: true,
                preset: true,
                ..About::default()
            },
            css: "".into(),
            pictures: [None, None],
            fonts: Vec::new(),
        }
    }
}

/// Leaves out what the user wrote and chose: it is never logged.
impl fmt::Debug for About {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("About")
            .field("enabled", &self.enabled)
            .field("options", &self.options.len())
            .finish_non_exhaustive()
    }
}

/// Leaves out the same.
impl fmt::Debug for SavedTheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedTheme")
            .field("about", &self.about)
            .field("css", &self.css.len())
            .field("pictures", &self.pictures)
            .field("fonts", &self.fonts)
            .finish()
    }
}

/// Keeps the theme between runs. Implemented outside this crate
/// (`flaxative_platform::themes::ThemeFiles`).
///
/// The returned futures must be runnable on any executor and must not block it. A save that
/// fails leaves what was saved before.
pub trait ThemeStore: Send + Sync {
    /// Replaces the saved theme; `None` removes it.
    fn save(&self, theme: Option<SavedTheme>) -> BoxFuture<'static, Result<(), FileError>>;

    /// Replaces what the saved theme says besides its files, which are neither read nor
    /// written.
    fn save_about(&self, about: About) -> BoxFuture<'static, Result<(), FileError>>;
}

/// Fetches a picture a theme links to, once the user asked for it. Implemented outside this
/// crate (`flaxative_platform::theme_downloads::ThemeDownloads`).
///
/// The returned future must be runnable on any executor and must not block it.
pub trait Downloads: Send + Sync {
    /// Reads at most `limit` bytes from `address`. The request says nothing about the user,
    /// and stays on the address's own host.
    fn download(
        &self,
        address: Url,
        limit: usize,
    ) -> BoxFuture<'static, Result<SoundBytes, DownloadError>>;
}

/// Why a picture was not downloaded. No variant carries its address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadError {
    /// The address, or one it leads to, is not one a theme may use.
    Refused,
    /// The server answered with this status.
    Status(u16),
    TooLarge,
    /// No answer, or not all of it.
    Failed,
}

/// Whether a picture may be downloaded from `address`: only over HTTPS, on the usual port, from
/// a server named by a domain, without a name or password.
#[must_use]
pub fn may_download(address: &Url) -> bool {
    address.scheme() == "https"
        && address.domain().is_some()
        && address.port().is_none()
        && address.username().is_empty()
        && address.password().is_none()
}

/// Plays the video behind the client, looped and without sound, and puts its frames on the
/// frame bus under `VideoKey::Wallpaper`. Implemented by the application.
pub trait WallpaperPlayer: Send + Sync {
    /// Opens `file`. The one before stays on the bus until this one shows a picture, which it
    /// does while paused too, and for good when it shows none. The future ends once it is known
    /// whether it does.
    fn open(&self, file: SoundBytes, playing: bool) -> BoxFuture<'static, Result<(), NotShown>>;
    fn play(&self, playing: bool);
    /// Closes the file and takes its frame off the bus.
    fn close(&self);
}

/// Why a file is not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotShown {
    /// It was tried and showed no picture.
    NoPicture,
    /// It was not tried, since too many wait already. What was shown stays.
    Busy,
    /// It was closed first, or the player does not run.
    Closed,
}

/// What the shell is handed: the store, and what it held when the client started.
#[derive(Clone)]
pub struct CustomTheme {
    pub store: Arc<dyn ThemeStore>,
    /// `None` leaves only files the user chooses.
    pub downloads: Option<Arc<dyn Downloads>>,
    /// `None` leaves only still pictures.
    pub player: Option<Arc<dyn WallpaperPlayer>>,
    pub start: Start,
}

/// Why the client starts without the theme it has: the theme may make it unusable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Without {
    /// The user started it with `--no-custom-theme`.
    Asked,
    /// It did not finish its last start with the theme.
    Crashed,
}

/// What the store held when the client started.
#[derive(Clone, Debug)]
pub enum Start {
    With(Result<Option<SavedTheme>, FileError>),
    /// None of the theme's files was read: it can only be turned off or removed.
    Without {
        why: Without,
        about: Result<Option<About>, FileError>,
    },
}

/// What a theme is compiled against.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surroundings {
    pub base: Theme,
    pub reduced_motion: bool,
    /// The window's size in logical pixels.
    pub viewport: Size,
    pub app_font: AppFontKind,
}

struct Worn {
    skin: Arc<Skin>,
    report: Arc<Report>,
    /// Every option declared by the active sheet, including ones not drawn as controls.
    declared_options: BTreeSet<String>,
    /// The options that change something here, as they are set.
    settings: Vec<Setting>,
    over: Surroundings,
}

impl Worn {
    fn new(
        sheet: &theme_css::Theme,
        options: &BTreeMap<String, String>,
        over: Surroundings,
    ) -> Result<Self, ThemeCssError> {
        let set = options.iter().map(|(name, css)| (&**name, &**css));
        let skin = Skin::new(
            &sheet.with_options(set),
            over.base,
            over.viewport,
            over.reduced_motion,
        )?;
        let declared = sheet.options();
        let declared_options = declared.iter().map(|option| option.name.clone()).collect();
        let settings = declared
            .into_iter()
            .filter(|own| skin.compiled().uses(&own.name))
            .map(|own| Setting {
                range: own.value.range(),
                value: options
                    .get(&own.name)
                    .and_then(|css| own.value.with(css))
                    .unwrap_or(own.value),
                name: own.name,
            })
            .collect();
        Ok(Self {
            declared_options,
            settings,
            report: Arc::new(Report::new(&skin.compiled().coverage)),
            skin,
            over,
        })
    }

    /// Whether a saved option belongs to the currently worn sheet. The imported and
    /// preset source share a saved map; a declaration absent from this sheet is dormant.
    fn declares_option(&self, name: &str) -> bool {
        self.declared_options.contains(name)
    }

    /// Whether `sheet`, which this was compiled from, looks the same over `over`.
    fn fits(&mut self, sheet: &theme_css::Theme, over: Surroundings) -> bool {
        let size = |over: Surroundings| (over.viewport.width, over.viewport.height);
        let fits = self.over.base == over.base
            && self.over.reduced_motion == over.reduced_motion
            && sheet.same_in(size(self.over), size(over));
        if fits {
            self.over = over;
        }
        fits
    }
}

/// The kept picture of a layer as it is drawn.
#[derive(Default)]
struct Prepared {
    /// The last request to prepare it.
    request: Request,
    /// What that was for.
    look: Option<Look>,
    /// It has to be prepared again, for the same look too.
    stale: bool,
    /// The file is a video, open in the player.
    video: bool,
    backdrop: Option<Backdrop>,
    failed: bool,
    candidate: Option<Candidate>,
}

impl Prepared {
    fn tries_video(&self) -> bool {
        self.candidate
            .as_ref()
            .is_some_and(|candidate| candidate.video)
    }
}

/// A file that takes the place of the kept one once it has shown a picture.
struct Candidate {
    request: Request,
    file: SoundBytes,
    look: Look,
    video: bool,
}

/// The file and transform a queued preparation needs. Queued work holds this weakly, so a
/// superseded task waiting for the decoder turn does not retain its file.
struct Preparation {
    file: SoundBytes,
    look: Look,
    layer: Layer,
}

/// Names one preparation, so that a late answer is told apart.
#[derive(Default)]
struct Request {
    version: u32,
    /// Strong only while this request is still wanted or its decode is running.
    work: Option<Arc<Preparation>>,
}

/// What has to be written to disk, from less to more.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Change {
    About,
    All,
}

pub struct UserTheme {
    address: Address,
    store: Arc<dyn ThemeStore>,
    downloads: Option<Arc<dyn Downloads>>,
    /// The download of each layer still running, by its number.
    downloading: [Option<u32>; 2],
    /// How many were started.
    downloaded: u32,
    player: Option<Arc<dyn WallpaperPlayer>>,
    /// The window is seen and has the focus ([`UserTheme::watch`]).
    watched: bool,
    /// What the player was last told, or would have been with a video open.
    playing: bool,
    /// The client started without the theme. `saved` then only holds what is said about it.
    without: Option<Without>,
    saved: Option<SavedTheme>,
    /// What is on disk could not be read.
    damaged: bool,
    /// The saved theme parsed; `None` when it cannot be used.
    sheet: Option<theme_css::Theme>,
    /// The option whose slider is held, and the value it is at. Only its release compiles the
    /// theme again.
    sliding: Option<(String, String)>,
    over: Surroundings,
    /// The theme is compiled again soon, for the window's new size.
    resizing: bool,
    worn: Option<Worn>,
    pictures: [Prepared; 2],
    /// How many preparations were asked for.
    requests: u32,
    /// While the timer runs: the last request for the kept video that the player refused.
    retry: Option<u32>,
    /// The faces of the saved font files.
    faces: Vec<FaceInfo>,
    /// Families, weight and text polarity. A change needs fresh face IDs in the glyph atlas.
    lettering: Option<(Vec<String>, Vec<String>, u16, bool, AppFontKind)>,
    in_use: InUse,
    problem: Option<String>,
    /// A failed disk write remains visible until its unsaved changes are written.
    save_problem: Option<String>,
    report_open: bool,
    /// The revision and contents of the save running.
    saving: Option<(u64, Change)>,
    save_version: u64,
    /// What the next save has to write: what changed since that one started, and what one
    /// that failed did not write.
    unsaved: Option<Change>,
    /// The next save follows the one running.
    save_again: bool,
}

impl UserTheme {
    #[must_use]
    pub fn new(custom: CustomTheme, over: Surroundings) -> Self {
        let (without, saved) = match custom.start {
            Start::With(saved) => (None, saved),
            Start::Without { why, about } => {
                let saved = about.map(|about| {
                    about.map(|about| SavedTheme {
                        about,
                        css: "".into(),
                        pictures: [None, None],
                        fonts: Vec::new(),
                    })
                });
                (Some(why), saved)
            }
        };
        let damaged = saved.is_err();
        let (saved, problem) = match saved {
            Ok(saved) => (saved, None),
            Err(error) => (None, Some(unreadable("The saved theme", &error))),
        };
        let without = without.filter(|_| damaged || saved.is_some());
        let mut theme = Self {
            address: Address::default(),
            store: custom.store,
            downloads: custom.downloads,
            downloading: [None, None],
            downloaded: 0,
            player: custom.player,
            watched: true,
            playing: !over.reduced_motion,
            without,
            saved,
            damaged,
            sheet: None,
            sliding: None,
            over,
            resizing: false,
            worn: None,
            pictures: [Prepared::default(), Prepared::default()],
            requests: 0,
            retry: None,
            faces: Vec::new(),
            lettering: None,
            in_use: InUse::default(),
            problem,
            save_problem: None,
            report_open: false,
            saving: None,
            save_version: 0,
            unsaved: None,
            save_again: false,
        };
        theme.open_saved();
        theme.wear_fonts();
        theme
    }

    /// Parses the saved theme, reads its fonts and wears it. One that is off is left alone, so
    /// that it cannot stop the client from starting.
    fn open_saved(&mut self) {
        let saved = self.saved.as_ref().filter(|saved| saved.about.enabled);
        let (None, Some(saved)) = (self.without, saved) else {
            return;
        };
        let source = if saved.about.preset { PRESET_CSS } else { &saved.css };
        match theme_css::Theme::parse(source.trim_start_matches('\u{feff}')) {
            Ok(sheet) => {
                self.sheet = Some(sheet);
                self.wear_skin();
                self.read_fonts();
            }
            Err(error) => self.problem = Some(unusable(error)),
        }
    }

    /// The theme to draw with over `over`: the custom one when it is on, else the base theme.
    pub fn follow(&mut self, over: Surroundings) -> Theme {
        self.over = over;
        self.follow_motion();
        self.wear();
        self.theme()
    }

    /// The window has the size `viewport` now. A theme that looks different in it is compiled
    /// again a moment later, not for every step while the window is dragged.
    pub fn resized(&mut self, viewport: Size) -> Task<Message> {
        let over = Surroundings {
            viewport,
            ..self.over
        };
        let (Some(worn), Some(sheet)) = (&mut self.worn, &self.sheet) else {
            return Task::none();
        };
        if self.resizing || worn.fits(sheet, over) {
            return Task::none();
        }
        self.resizing = true;
        Task::perform(later(RESIZE_PAUSE), |()| Message::Resized)
    }

    /// Whether the window is on screen and has the focus: a video behind the client stands
    /// still otherwise.
    pub fn watch(&mut self, watched: bool) {
        self.watched = watched;
        self.follow_motion();
    }

    /// Whether a video behind the client plays.
    #[must_use]
    pub const fn moving(&self) -> bool {
        self.watched && !self.over.reduced_motion
    }

    /// Whether the actual drawn wallpaper is a video and the window allows movement.
    /// Only that state needs the video generation watcher; GIF/still rendering stays as is.
    pub(crate) fn moving_video(&self) -> bool {
        self.moving() && matches!(self.pictures[0].backdrop.as_ref(), Some(Backdrop::Video))
    }

    fn follow_motion(&mut self) {
        let playing = self.watched && !self.over.reduced_motion && wallpaper::shows_video();
        if playing == self.playing {
            return;
        }
        self.playing = playing;
        let mut pictures = self.pictures.iter();
        if let Some(player) = &self.player
            && pictures.any(|picture| picture.video || picture.tries_video())
        {
            player.play(playing);
        }
    }

    #[must_use]
    pub fn theme(&self) -> Theme {
        self.worn
            .as_ref()
            .map_or(self.over.base, |worn| worn.skin.theme())
    }

    #[must_use]
    pub fn is_worn(&self) -> bool {
        self.worn.is_some()
    }

    fn wear(&mut self) {
        self.wear_skin();
        self.wear_fonts();
    }

    fn wear_skin(&mut self) {
        let saved = self.saved.as_ref();
        let enabled = saved.filter(|saved| saved.about.enabled);
        let (Some(sheet), Some(saved)) = (&self.sheet, enabled) else {
            self.worn = None;
            return;
        };
        let worn = self.worn.as_mut();
        if worn.is_some_and(|worn| worn.fits(sheet, self.over)) {
            return;
        }
        match Worn::new(sheet, &saved.about.options, self.over) {
            Ok(worn) => self.worn = Some(worn),
            Err(error) => {
                self.worn = None;
                self.sheet = None;
                self.problem = Some(unusable(error));
            }
        }
    }

    /// Writes the client's text in the fonts of the skin it wears, or in its own.
    fn wear_fonts(&mut self) {
        let lettering = self
            .worn
            .as_ref()
            .map(|worn| {
                let body = worn.skin.style(Part::Body, States::NONE);
                let compiled = worn.skin.compiled();
                let families = body
                    .font_family
                    .clone()
                    .filter(|names| !names.is_empty())
                    .unwrap_or_else(|| compiled.font_families(Part::Body, "--font-sans"));
                let mono = compiled.font_families(Part::Body, "--font-mono");
                let theme = worn.skin.theme();
                let colors = theme.colors();
                let luma = |c: iced::Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
                let light_on_dark =
                    luma(colors.text_chat) > 0.5 && luma(colors.background_primary) < 0.5;
                // The custom font keeps its exact existing family, weights and coverage transfer.
                // Avoid touching its glyph atlas when only the device fallback preference changes.
                let app_font =
                    if families.is_empty() && self.faces.iter().all(|face| face.monospaced) {
                        self.over.app_font
                    } else {
                        AppFontKind::FluxerSans
                    };
                (
                    families,
                    mono,
                    body.font_weight.unwrap_or(400),
                    light_on_dark,
                    app_font,
                )
            })
            .or_else(|| {
                (self.over.app_font == AppFontKind::System)
                    .then(|| (Vec::new(), Vec::new(), 400, false, AppFontKind::System))
            });
        if self.lettering == lettering {
            return;
        }
        self.in_use = if let Some((families, mono, weight, light_on_dark, app_font)) = &lettering {
            let chosen = if self.worn.is_some() {
                self.faces.as_slice()
            } else {
                &[]
            };
            user_fonts::wear(chosen, families, mono, *weight, *light_on_dark, *app_font)
        } else {
            user_fonts::take_off();
            InUse::default()
        };
        self.lettering = lettering;
    }

    /// Reads the saved font files again and wears them.
    fn read_fonts(&mut self) {
        let files = self.saved.iter().flat_map(|saved| &saved.fonts);
        self.faces = files.flat_map(user_fonts::faces).collect();
        self.lettering = None;
        self.wear_fonts();
    }

    /// The pictures behind the client, in the order of [`Layer::ALL`], when there is one.
    #[must_use]
    pub fn pictures(&self) -> Option<[Option<Backdrop>; 2]> {
        let backdrops = self.pictures.each_ref().map(|picture| &picture.backdrop);
        backdrops
            .iter()
            .any(|backdrop| backdrop.is_some())
            .then(|| backdrops.map(Clone::clone))
    }

    /// Where the theme links to for the picture of `layer`, when the client may download it.
    fn address(&self, layer: Layer) -> Option<Url> {
        let skin = &self.worn.as_ref()?.skin;
        let typed = self.address.0.trim();
        let source = if layer == Layer::Wallpaper && !typed.is_empty() {
            typed
        } else {
            layer.address(skin)?
        };
        let address = Url::parse(source).ok()?;
        may_download(&address).then_some(address)
    }

    #[must_use]
    pub fn model(&self) -> Model {
        let pictures = Layer::ALL.into_iter().zip(&self.pictures).enumerate();
        let about = self.saved.as_ref().map(|saved| &saved.about);
        Model {
            name: about.map(|about| about.name.clone()),
            address: self.address.clone(),
            enabled: about.is_some_and(|about| about.enabled),
            preset: about.is_some_and(|about| about.preset),
            has_import: self
                .saved
                .as_ref()
                .is_some_and(|saved| !saved.css.is_empty()),
            without: self.without,
            removable: about.is_some() || self.damaged,
            problem: match (&self.problem, &self.save_problem) {
                (Some(problem), Some(save)) => Some(format!("{problem}\n{save}")),
                _ => self.problem.clone().or_else(|| self.save_problem.clone()),
            },
            pictures: pictures
                .filter(|(_, (_, prepared))| prepared.look.is_some())
                .map(|(index, (layer, prepared))| Picture {
                    layer,
                    file: if prepared.failed {
                        PictureFile::Unreadable
                    } else if self.picture(index).is_some() {
                        PictureFile::Chosen
                    } else {
                        PictureFile::Missing
                    },
                    host: self.downloads.as_ref().and_then(|_| {
                        let address = self.address(layer)?;
                        address.domain().map(str::to_owned)
                    }),
                    downloading: self.downloading[index].is_some(),
                    checking: prepared.candidate.is_some(),
                })
                .collect(),
            fonts: self.worn.as_ref().map(|_| Fonts {
                chosen: !self.faces.is_empty(),
                in_use: self.in_use.clone(),
            }),
            settings: self.settings(),
            settings_changed: self.worn.as_ref().is_some_and(|worn| {
                about.is_some_and(|about| {
                    about.options.keys().any(|name| worn.declares_option(name))
                        || about.sidebar_width.is_some()
                        || about.voice_chat_width.is_some()
                })
            }),
            sidebar_width: about.and_then(|about| about.sidebar_width),
            voice_chat_width: about.and_then(|about| about.voice_chat_width),
            report: self.worn.as_ref().map(|worn| Arc::clone(&worn.report)),
            report_open: self.report_open,
        }
    }

    fn settings(&self) -> Vec<Setting> {
        let worn = self.worn.as_ref();
        let mut settings = worn.map_or_else(Vec::new, |worn| worn.settings.clone());
        if let Some((name, css)) = &self.sliding
            && let Some(held) = settings.iter_mut().find(|setting| setting.name == *name)
            && let Some(value) = held.value.with(css)
        {
            held.value = value;
        }
        settings
    }

    /// Sets the option `name` to `css` and wears the theme with it.
    fn set_option(&mut self, name: String, css: &str) {
        let (Some(saved), Some(sheet)) = (&mut self.saved, &self.sheet) else {
            return;
        };
        let options = sheet.options();
        let Some(own) = options.iter().find(|option| option.name == name) else {
            return;
        };
        let set = &mut saved.about.options;
        match own.value.with(css) {
            Some(value) if value == own.value => set.remove(&name),
            Some(value) => set.insert(name, value.to_string()),
            None => return,
        };
        self.worn = None;
        self.wear();
    }

    fn picture(&self, index: usize) -> Option<&SoundBytes> {
        self.saved.as_ref()?.pictures[index].as_ref()
    }

    pub fn update(
        &mut self,
        message: Message,
        files: &Arc<dyn SoundFileReader>,
        dialogs: Option<&dyn Dialogs>,
    ) -> Task<Message> {
        let recovers = matches!(
            message,
            Message::Enable(_) | Message::Remove | Message::Saved { .. }
        );
        if self.without.is_some() && !recovers {
            return Task::none();
        }
        if matches!(
            message,
            Message::SelectPreset(_)
                | Message::Enable(false)
                | Message::Remove
                | Message::Read(Some(_))
        ) {
            self.address = Address::default();
        }
        let change = match message {
            Message::AddressChanged(address) => {
                self.address = address;
                return Task::none();
            }
            Message::Import => {
                return pick(files, dialogs, CSS_FILTER, MAX_SOURCE, Message::Read);
            }
            Message::Read(None) | Message::PictureRead(_, None) => return Task::none(),
            // The shell follows every message with the window's size.
            Message::Resized => {
                self.resizing = false;
                return Task::none();
            }
            Message::Read(Some((name, read))) => {
                let imported = read
                    .map_err(|error| unreadable("The file", &error))
                    .and_then(|bytes| self.import(&name, bytes.as_slice()));
                self.problem = imported.err();
                if self.problem.is_some() {
                    return Task::none();
                }
                Change::All
            }
            Message::SelectPreset(preset) => {
                if self.damaged {
                    return Task::none();
                }
                let first = self.saved.is_none();
                let saved = self.saved.get_or_insert_with(SavedTheme::built_in);
                saved.about.preset = preset;
                saved.about.enabled = true;
                self.problem = None;
                self.sheet = None;
                self.worn = None;
                self.downloading = [None, None];
                self.sliding = None;
                self.open_saved();
                if first { Change::All } else { Change::About }
            }
            Message::Enable(enabled) => {
                let Some(saved) = &mut self.saved else {
                    return Task::none();
                };
                saved.about.enabled = enabled;
                self.problem = None;
                if self.sheet.is_none() {
                    self.open_saved();
                }
                self.wear();
                Change::About
            }
            Message::Remove => {
                self.saved = None;
                self.damaged = false;
                self.without = None;
                self.sheet = None;
                self.downloading = [None, None];
                self.problem = None;
                self.report_open = false;
                self.wear();
                self.read_fonts();
                Change::All
            }
            Message::ChoosePicture(layer) => {
                let filter = match layer {
                    Layer::Wallpaper => WALLPAPER_FILTER,
                    Layer::Overlay => IMAGE_FILTER,
                };
                return pick(
                    files,
                    dialogs,
                    filter,
                    wallpaper::MAX_BYTES,
                    move |picked| Message::PictureRead(layer, picked.map(|(_, read)| read)),
                );
            }
            Message::PictureRead(_, Some(Err(error))) => {
                self.problem = Some(unreadable("The picture", &error));
                return Task::none();
            }
            Message::PictureRead(layer, Some(Ok(bytes))) => return self.offer(layer, bytes),
            Message::ForgetPicture(layer) => {
                self.forget_picture(index(layer));
                Change::All
            }
            Message::Download(layer) => return self.download(layer),
            Message::Downloaded {
                layer,
                number,
                read,
            } => {
                if self.downloading[index(layer)] != Some(number) {
                    return Task::none();
                }
                self.downloading[index(layer)] = None;
                self.problem = Some(match read {
                    Ok(bytes) if wallpaper::is_usable(layer, bytes.as_slice()) => {
                        if layer == Layer::Wallpaper {
                            self.address = Address::default();
                        }
                        return self.offer(layer, bytes);
                    }
                    Ok(_) => "What the address leads to is not a picture.".to_owned(),
                    Err(error) => not_downloaded(error),
                });
                return Task::none();
            }
            Message::ChooseFonts => return pick_fonts(files, dialogs),
            Message::FontsRead(files) if files.is_empty() => return Task::none(),
            Message::FontsRead(files) => {
                self.add_fonts(files);
                Change::All
            }
            Message::ForgetFonts => {
                if let Some(saved) = &mut self.saved {
                    saved.fonts.clear();
                }
                self.problem = None;
                self.read_fonts();
                Change::All
            }
            Message::Prepared {
                layer,
                version,
                backdrop,
            } => {
                let kept = self.pictures[index(layer)].request.version == version;
                if kept && backdrop == Err(NotShown::Busy) {
                    return self.retry_later(version);
                }
                if !self.prepared(index(layer), version, backdrop) {
                    return Task::none();
                }
                Change::All
            }
            // The shell prepares what is stale after every message.
            Message::Retry => {
                let refused = self.retry.take();
                let mut pictures = self.pictures.iter_mut();
                if let Some(picture) =
                    pictures.find(|picture| Some(picture.request.version) == refused)
                {
                    picture.stale = true;
                }
                return Task::none();
            }
            Message::SlideOption { name, css } => {
                self.sliding = Some((name, css));
                return Task::none();
            }
            Message::SlidOption => {
                let Some((name, css)) = self.sliding.take() else {
                    return Task::none();
                };
                self.set_option(name, &css);
                Change::About
            }
            Message::SetOption { name, css } => {
                self.set_option(name, &css);
                Change::About
            }
            Message::SidebarResized(width) => {
                use flaxative_core::ui::{SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};
                let Some(saved) = &mut self.saved else {
                    return Task::none();
                };
                saved.about.sidebar_width = Some(width.clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX));
                Change::About
            }
            Message::VoiceChatResized(width) => {
                let Some(saved) = &mut self.saved else {
                    return Task::none();
                };
                saved.about.voice_chat_width =
                    Some(crate::screens::main::voice_chat::clamp_width(width));
                Change::About
            }
            Message::ResetOptions => {
                if let Some(saved) = &mut self.saved {
                    if let Some(worn) = &self.worn {
                        // Do not erase edits belonging to a stylesheet that is not selected.
                        saved.about.options.retain(|name, _| !worn.declares_option(name));
                    }
                    saved.about.sidebar_width = None;
                    saved.about.voice_chat_width = None;
                }
                self.sliding = None;
                self.worn = None;
                self.wear();
                Change::About
            }
            Message::ToggleReport => {
                self.report_open = !self.report_open;
                return Task::none();
            }
            Message::Saved { version, result } => {
                let Some((_, written)) = self.saving.filter(|(pending, _)| *pending == version)
                else {
                    return Task::none();
                };
                self.saving = None;
                let again = std::mem::take(&mut self.save_again);
                match result {
                    Ok(()) => self.save_problem = None,
                    Err(error) => {
                        self.unsaved = self.unsaved.max(Some(written));
                        if !again {
                            self.save_problem = Some(match error {
                                FileError::Io(message) => {
                                    format!("The theme could not be saved: {message}")
                                }
                                _ => "The theme could not be saved.".to_owned(),
                            });
                        }
                    }
                }
                if !again {
                    return Task::none();
                }
                return self.save();
            }
        };
        self.unsaved = self.unsaved.max(Some(change));
        self.save()
    }

    /// Takes the CSS file `name` as the theme and turns it on. The theme there was stays when
    /// the file cannot be used; the pictures and fonts chosen for it stay in any case, and so
    /// does an option the user set, unless the file has another value for it than before.
    fn import(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let css = std::str::from_utf8(bytes)
            .map_err(|_| "The file is not UTF-8 text, so it cannot be a theme.".to_owned())?;
        let css = css.strip_prefix('\u{feff}').unwrap_or(css);
        let sheet = theme_css::Theme::parse(css).map_err(unusable)?;
        let options = self.options_for(&sheet);
        let worn = Worn::new(&sheet, &options, self.over).map_err(unusable)?;
        self.sheet = Some(sheet);
        self.sliding = None;
        self.downloading = [None, None];
        self.worn = Some(worn);
        self.damaged = false;
        let sidebar_width = self
            .saved
            .as_ref()
            .and_then(|saved| saved.about.sidebar_width);
        let voice_chat_width = self
            .saved
            .as_ref()
            .and_then(|saved| saved.about.voice_chat_width);
        let chosen = self.saved.take().map(|saved| (saved.pictures, saved.fonts));
        let (pictures, fonts) = chosen.unwrap_or_default();
        self.saved = Some(SavedTheme {
            about: About {
                name: Path::new(name).file_stem().map_or_else(
                    || name.to_owned(),
                    |stem| stem.to_string_lossy().into_owned(),
                ),
                enabled: true,
                options,
                sidebar_width,
                voice_chat_width,
                preset: false,
            },
            css: css.into(),
            pictures,
            fonts,
        });
        // Not read yet when the theme there was is off.
        self.read_fonts();
        Ok(())
    }

    /// The options the user set that still mean the same in `sheet`.
    fn options_for(&self, sheet: &theme_css::Theme) -> BTreeMap<String, String> {
        let Some(saved) = &self.saved else {
            return BTreeMap::new();
        };
        if saved.about.options.is_empty() {
            return BTreeMap::new();
        }
        let Ok(before) = theme_css::Theme::parse(&saved.css) else {
            return BTreeMap::new();
        };
        let (before, now) = (before.options(), sheet.options());
        let own = |options: &[ThemeOption], name: &str| {
            let option = options.iter().find(|option| option.name == name)?;
            Some(option.value.clone())
        };
        let mut options = saved.about.options.clone();
        options.retain(|name, css| {
            own(&now, name).is_some_and(|value| {
                let was = own(&before, name).map(|value| value.to_string());
                was == Some(value.to_string()) && value.with(css).is_some()
            })
        });
        options
    }

    fn forget_picture(&mut self, index: usize) {
        self.downloading[index] = None;
        self.withdraw(index);
        if let Some(saved) = &mut self.saved {
            saved.pictures[index] = None;
            self.pictures[index].stale = true;
        }
    }

    /// Tries `file` for `layer`. It takes the place of the one kept once it shows a picture
    /// ([`UserTheme::prepared`]).
    fn offer(&mut self, layer: Layer, file: SoundBytes) -> Task<Message> {
        let index = index(layer);
        self.downloading[index] = None;
        self.problem = None;
        // The theme was turned off meanwhile, or another one shows nothing here.
        let Some(look) = self.look(layer) else {
            return Task::none();
        };
        self.withdraw(index);
        let mut request = self.request();
        let video = self.plays(layer, &file);
        let work = self.prepare(layer, &mut request, file.clone(), look, video);
        self.pictures[index].candidate = Some(Candidate {
            request,
            file,
            look,
            video,
        });
        work
    }

    /// Gives up the file tried for a layer. The player may show it already.
    fn withdraw(&mut self, index: usize) {
        let picture = &mut self.pictures[index];
        if !picture.candidate.take().is_some_and(|tried| tried.video) {
            return;
        }
        if picture.video {
            picture.stale = true;
        } else if let Some(player) = &self.player {
            player.close();
        }
    }

    /// Asks for the kept video again in a moment, after the player refused its request
    /// `version`: it may show a file that was given up. One timer runs at a time.
    fn retry_later(&mut self, version: u32) -> Task<Message> {
        if self.retry.replace(version).is_some() {
            return Task::none();
        }
        Task::perform(later(BUSY_PAUSE), |()| Message::Retry)
    }

    /// Takes the answer of the preparation `version`, unless it is a refusal of the kept video
    /// ([`UserTheme::retry_later`]). Whether another file is kept now.
    fn prepared(
        &mut self,
        index: usize,
        version: u32,
        backdrop: Result<Backdrop, NotShown>,
    ) -> bool {
        let picture = &mut self.pictures[index];
        if picture.request.version == version {
            picture.request.work = None;
            if backdrop == Err(NotShown::Closed) {
                self.problem = Some(NOT_RUNNING.to_owned());
            }
            picture.failed = backdrop == Err(NotShown::NoPicture);
            picture.backdrop = backdrop.ok();
            return false;
        }
        let tried = picture
            .candidate
            .take_if(|tried| tried.request.version == version);
        let (Some(tried), Some(saved)) = (tried, &mut self.saved) else {
            return false;
        };
        let kept = &mut saved.pictures[index];
        let backdrop = match backdrop {
            Ok(backdrop) => backdrop,
            Err(why) => {
                let problem = match why {
                    NotShown::NoPicture => {
                        // Opening the other file stopped the kept one before it had shown anything.
                        picture.stale |= tried.video && picture.video && picture.backdrop.is_none();
                        format!("The file is not a picture {} can show.", crate::app::TITLE)
                    }
                    NotShown::Busy => TOO_MANY_WAIT.to_owned(),
                    NotShown::Closed => NOT_RUNNING.to_owned(),
                };
                let stays = if kept.is_some() {
                    " The one before stays."
                } else {
                    ""
                };
                self.problem = Some(format!("{problem}{stays}"));
                return false;
            }
        };
        if let Some(player) = &self.player
            && picture.video
            && !tried.video
        {
            player.close();
        }
        *kept = Some(tried.file);
        let mut request = tried.request;
        request.work = None;
        *picture = Prepared {
            request,
            look: Some(tried.look),
            video: tried.video,
            backdrop: Some(backdrop),
            ..Prepared::default()
        };
        true
    }

    fn request(&mut self) -> Request {
        self.requests = self.requests.wrapping_add(1);
        Request {
            version: self.requests,
            work: None,
        }
    }

    /// The look of `layer` in the theme worn, when it shows a picture there.
    fn look(&self, layer: Layer) -> Option<Look> {
        Look::of(&self.worn.as_ref()?.skin, layer)
    }

    /// Whether `file` is a video for the player.
    fn plays(&self, layer: Layer, file: &SoundBytes) -> bool {
        layer == Layer::Wallpaper && self.player.is_some() && wallpaper::is_video(file.as_slice())
    }

    fn download(&mut self, layer: Layer) -> Task<Message> {
        let index = index(layer);
        let (Some(downloads), Some(address), None) = (
            &self.downloads,
            self.address(layer),
            self.downloading[index],
        ) else {
            return Task::none();
        };
        let read = downloads.download(address, wallpaper::MAX_BYTES);
        self.downloaded = self.downloaded.wrapping_add(1);
        let number = self.downloaded;
        self.downloading[index] = Some(number);
        self.problem = None;
        Task::perform(read, move |read| Message::Downloaded {
            layer,
            number,
            read,
        })
    }

    /// Adds `files` to the fonts chosen before: a family often comes in several folders. What
    /// cannot be used is left out, and the user is told.
    fn add_fonts(&mut self, files: Vec<Result<SoundBytes, FileError>>) {
        let Some(saved) = &mut self.saved else {
            return;
        };
        self.problem = None;
        for file in files {
            let problem = match file {
                Ok(file) if saved.fonts.contains(&file) => continue,
                Ok(file) if user_fonts::faces(&file).is_empty() => {
                    "One of the files is not a TrueType or OpenType font. WOFF2 is not read."
                        .to_owned()
                }
                Ok(_) if saved.fonts.len() >= user_fonts::MAX_FILES => {
                    format!("Only {} font files can be kept.", user_fonts::MAX_FILES)
                }
                Ok(file) => {
                    saved.fonts.push(file);
                    continue;
                }
                Err(error) => unreadable("One of the font files", &error),
            };
            self.problem = Some(problem);
        }
        self.read_fonts();
    }

    /// Saves what is unsaved, after the save already running.
    fn save(&mut self) -> Task<Message> {
        if self.saving.is_some() {
            self.save_again = true;
            return Task::none();
        }
        let Some(change) = self.unsaved.take() else {
            return Task::none();
        };
        self.save_version = self.save_version.wrapping_add(1);
        let version = self.save_version;
        self.saving = Some((version, change));
        let saved = match (change, &self.saved) {
            (Change::About, Some(saved)) => self.store.save_about(saved.about.clone()),
            _ => self.store.save(self.saved.clone()),
        };
        Task::perform(saved, move |result| Message::Saved { version, result })
    }

    /// Prepares the pictures whose file or look changed, away from the UI thread.
    pub fn prepare_pictures(&mut self) -> Task<Message> {
        Task::batch(Layer::ALL.map(|layer| self.prepare_picture(layer)))
    }

    fn prepare_picture(&mut self, layer: Layer) -> Task<Message> {
        let index = index(layer);
        let look = self.look(layer);
        if look.is_none() {
            self.withdraw(index);
        }
        let picture = &self.pictures[index];
        // The kept video waits for the answer of the one tried, which the player has open.
        let stale = picture.stale && !picture.tries_video();
        if picture.look == look && !stale {
            return Task::none();
        }
        // The look is not in the frames of a video.
        if picture.video && !stale && look.is_some() {
            self.pictures[index].look = look;
            return Task::none();
        }
        let file = look.and_then(|look| Some((look, self.picture(index)?.clone())));
        let video = file
            .as_ref()
            .is_some_and(|(_, file)| self.plays(layer, file));
        let mut request = self.request();
        let work = match file {
            Some((look, file)) => self.prepare(layer, &mut request, file, look, video),
            None => {
                if let Some(player) = self.player.as_ref().filter(|_| self.pictures[index].video) {
                    player.close();
                }
                self.pictures[index].backdrop = None;
                Task::none()
            }
        };
        let before = std::mem::take(&mut self.pictures[index]);
        self.pictures[index] = Prepared {
            request,
            look,
            video,
            // Shown until the new one is there.
            backdrop: before.backdrop,
            candidate: before.candidate,
            ..Prepared::default()
        };
        work
    }

    /// Opens a video in the player, or decodes a picture away from the UI thread.
    fn prepare(
        &self,
        layer: Layer,
        request: &mut Request,
        file: SoundBytes,
        look: Look,
        video: bool,
    ) -> Task<Message> {
        let version = request.version;
        let answer = move |backdrop| Message::Prepared {
            layer,
            version,
            backdrop,
        };
        if let Some(player) = self.player.as_ref().filter(|_| video) {
            return Task::perform(player.open(file, self.playing), move |opened| {
                answer(opened.map(|()| Backdrop::Video))
            });
        }
        let preparation = Arc::new(Preparation { file, look, layer });
        request.work = Some(Arc::clone(&preparation));
        let queued = Arc::downgrade(&preparation);
        let work = move || {
            // One at a time: each may take hundreds of megabytes. Queued work owns no file
            // bytes while waiting; if its request was replaced, the weak upgrade fails.
            static TURN: Mutex<()> = Mutex::new(());
            let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
            let preparation = queued.upgrade()?;
            wallpaper::decode(
                preparation.file.clone(),
                preparation.look,
                preparation.layer,
            )
        };
        Task::perform(off_thread(work), move |decoded| {
            answer(decoded.ok_or(NotShown::NoPicture))
        })
    }
}

const fn index(layer: Layer) -> usize {
    match layer {
        Layer::Wallpaper => 0,
        Layer::Overlay => 1,
    }
}

type Picked = Option<(String, Result<SoundBytes, FileError>)>;

/// Asks for a file and reads up to `limit` bytes of it.
fn pick(
    files: &Arc<dyn SoundFileReader>,
    dialogs: Option<&dyn Dialogs>,
    filter: FileFilter,
    limit: usize,
    answer: impl Fn(Picked) -> Message + Send + 'static,
) -> Task<Message> {
    let Some(dialogs) = dialogs else {
        return Task::none();
    };
    let picked = dialogs.pick_filtered(false, filter);
    let files = Arc::clone(files);
    Task::perform(
        async move {
            let file = picked.await.into_iter().next()?;
            let read = files.read(file.path, limit).await;
            Some((file.name, read))
        },
        answer,
    )
}

/// Asks for font files and reads them.
fn pick_fonts(files: &Arc<dyn SoundFileReader>, dialogs: Option<&dyn Dialogs>) -> Task<Message> {
    let Some(dialogs) = dialogs else {
        return Task::none();
    };
    let picked = dialogs.pick_filtered(true, FONT_FILTER);
    let files = Arc::clone(files);
    Task::perform(
        async move {
            let mut read = Vec::new();
            // One more than can be kept, so that the user is told.
            for file in picked.await.into_iter().take(user_fonts::MAX_FILES + 1) {
                read.push(files.read(file.path, user_fonts::MAX_BYTES).await);
            }
            read
        },
        Message::FontsRead,
    )
}

fn unreadable(what: &str, error: &FileError) -> String {
    match error {
        FileError::TooLarge => format!("{what} is too large."),
        FileError::Io(message) => format!("{what} could not be read: {message}"),
        FileError::Unsupported => format!("{what} could not be read."),
    }
}

fn not_downloaded(error: DownloadError) -> String {
    match error {
        DownloadError::Refused => {
            "The picture was not downloaded: its address leads somewhere a theme may not use."
                .to_owned()
        }
        DownloadError::Status(status) => {
            format!("The picture was not downloaded: the server answered {status}.")
        }
        DownloadError::TooLarge => "The picture is too large.".to_owned(),
        DownloadError::Failed => {
            "The picture was not downloaded. Check your connection and try again.".to_owned()
        }
    }
}

fn unusable(error: ThemeCssError) -> String {
    format!("The theme cannot be used: {error}.")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::*;

    const CSS: &str = ":root { --background-primary: #102030 }
        body::before { content: ''; background: url(https://a.example/b.png) center / cover }";

    const CSS_BLUE: &str = ":root { --background-primary: #0000ff }";

    #[derive(Debug, PartialEq)]
    enum Write {
        All(Option<SavedTheme>),
        About(About),
    }

    /// Remembers what it was asked to save.
    #[derive(Default)]
    struct Kept(Mutex<Vec<Write>>);

    impl Kept {
        fn told(&self) -> Vec<Write> {
            std::mem::take(&mut self.0.lock().unwrap())
        }
    }

    impl ThemeStore for Kept {
        fn save(&self, theme: Option<SavedTheme>) -> BoxFuture<'static, Result<(), FileError>> {
            self.0.lock().unwrap().push(Write::All(theme));
            Box::pin(async { Ok(()) })
        }

        fn save_about(&self, about: About) -> BoxFuture<'static, Result<(), FileError>> {
            self.0.lock().unwrap().push(Write::About(about));
            Box::pin(async { Ok(()) })
        }
    }

    struct NoFiles;

    impl SoundFileReader for NoFiles {
        fn read(
            &self,
            _path: PathBuf,
            _max_bytes: usize,
        ) -> BoxFuture<'static, Result<SoundBytes, FileError>> {
            Box::pin(async { Err(FileError::Unsupported) })
        }
    }

    const OVER: Surroundings = Surroundings {
        base: Theme::DARK,
        reduced_motion: false,
        viewport: Size::new(1280.0, 720.0),
        app_font: AppFontKind::FluxerSans,
    };

    fn starting(start: Start) -> (UserTheme, Arc<Kept>) {
        let store = Arc::new(Kept::default());
        let custom = CustomTheme {
            store: Arc::clone(&store) as Arc<dyn ThemeStore>,
            downloads: None,
            player: None,
            start,
        };
        (UserTheme::new(custom, OVER), store)
    }

    fn started(saved: Option<SavedTheme>) -> (UserTheme, Arc<Kept>) {
        starting(Start::With(Ok(saved)))
    }

    /// Remembers what it was asked for, and answers nothing.
    #[derive(Default)]
    struct Outside(Mutex<Vec<String>>);

    impl Outside {
        fn told(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap())
        }

        fn tell(&self, what: String) {
            self.0.lock().unwrap().push(what);
        }
    }

    impl Downloads for Outside {
        fn download(
            &self,
            address: Url,
            _limit: usize,
        ) -> BoxFuture<'static, Result<SoundBytes, DownloadError>> {
            self.tell(address.into());
            Box::pin(async { Err(DownloadError::Failed) })
        }
    }

    impl WallpaperPlayer for Outside {
        fn open(
            &self,
            file: SoundBytes,
            playing: bool,
        ) -> BoxFuture<'static, Result<(), NotShown>> {
            self.tell(format!("open {} {playing}", file.as_slice().len()));
            Box::pin(async { Ok(()) })
        }

        fn play(&self, playing: bool) {
            self.tell(format!("play {playing}"));
        }

        fn close(&self) {
            self.tell("close".to_owned());
        }
    }

    fn connected(css: &str) -> (UserTheme, Arc<Outside>) {
        let outside = Arc::new(Outside::default());
        let custom = CustomTheme {
            store: Arc::new(Kept::default()),
            downloads: Some(Arc::clone(&outside) as Arc<dyn Downloads>),
            player: Some(Arc::clone(&outside) as Arc<dyn WallpaperPlayer>),
            start: Start::With(Ok(Some(saved(css)))),
        };
        let mut theme = UserTheme::new(custom, OVER);
        drop(theme.prepare_pictures());
        (theme, outside)
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
    const WEBM: &[u8] = b"\x1a\x45\xdf\xa3\x01\0\0\0";

    fn saved(css: &str) -> SavedTheme {
        SavedTheme {
            about: About {
                name: "Mine".to_owned(),
                enabled: true,
                options: BTreeMap::new(),
                sidebar_width: None,
                voice_chat_width: None,
                preset: false,
            },
            css: css.into(),
            pictures: [None, None],
            fonts: Vec::new(),
        }
    }

    fn send(theme: &mut UserTheme, message: Message) {
        let files: Arc<dyn SoundFileReader> = Arc::new(NoFiles);
        drop(theme.update(message, &files, None));
        drop(theme.prepare_pictures());
    }

    fn finish_save(theme: &mut UserTheme, result: Result<(), FileError>) {
        let version = theme.saving.expect("a write is running").0;
        send(theme, Message::Saved { version, result });
    }

    #[test]
    fn sidebar_width_survives_restart_and_reimport_until_reset() {
        let css = "[class*='dmListContainer_'] { width: 270px }";
        let (mut theme, store) = started(Some(saved(css)));
        send(&mut theme, Message::SidebarResized(365));
        let mut restored = saved(css);
        restored.about.sidebar_width = Some(365);
        assert_eq!(store.told(), [Write::About(restored.about.clone())]);
        let (mut theme, _) = started(Some(restored));
        assert_eq!(theme.model().sidebar_width, Some(365));
        send(&mut theme, read("Mine.css", css.as_bytes()));
        assert_eq!(theme.model().sidebar_width, Some(365));
        assert!(theme.model().settings_changed);
        send(&mut theme, Message::ResetOptions);
        assert_eq!(theme.model().sidebar_width, None);
        assert!(!theme.model().settings_changed);
    }

    #[test]
    fn voice_chat_width_survives_restart_import_and_resets_independently() {
        let css = "[class*='memberList_'] { width: 280px }";
        let (mut theme, store) = started(Some(saved(css)));
        send(&mut theme, Message::VoiceChatResized(560));
        let mut restored = saved(css);
        restored.about.voice_chat_width = Some(560);
        assert_eq!(store.told(), [Write::About(restored.about.clone())]);
        let (mut theme, _) = started(Some(restored));
        assert_eq!(theme.model().voice_chat_width, Some(560));
        send(&mut theme, read("Mine.css", css.as_bytes()));
        assert_eq!(theme.model().voice_chat_width, Some(560));
        send(&mut theme, Message::VoiceChatResized(u16::MAX));
        assert_eq!(theme.model().voice_chat_width, Some(900));
        assert_eq!(theme.model().sidebar_width, None);
        send(&mut theme, Message::ResetOptions);
        assert_eq!(theme.model().voice_chat_width, None);
    }

    fn read(name: &str, css: &[u8]) -> Message {
        Message::Read(Some((name.to_owned(), Ok(css.to_vec().into()))))
    }

    #[test]
    fn an_imported_theme_is_worn_and_saved() {
        let (mut theme, store) = started(None);
        assert_eq!(theme.theme(), Theme::DARK);
        assert_eq!(theme.model(), Model::default());

        let css = format!("\u{feff}{CSS}");
        send(&mut theme, read("My theme.css", css.as_bytes()));
        let background = theme.theme().colors().background_primary;
        assert_eq!(background, iced::Color::from_rgb8(0x10, 0x20, 0x30));
        let model = theme.model();
        assert_eq!(model.name.as_deref(), Some("My theme"));
        assert!(model.enabled && model.report.is_some() && model.problem.is_none());
        let kept = store.told();
        let [Write::All(Some(kept))] = kept.as_slice() else {
            panic!("{kept:?}");
        };
        assert_eq!(&*kept.css, CSS);
    }

    #[test]
    fn a_file_that_cannot_be_used_leaves_the_theme_as_it_was() {
        let (mut theme, store) = started(Some(saved(CSS)));
        let worn = theme.theme();
        for bad in [&b"\xff\xfe"[..], &vec![b'('; 100_000]] {
            send(&mut theme, read("bad.css", bad));
            assert_eq!(theme.theme(), worn);
            let model = theme.model();
            assert_eq!(model.name.as_deref(), Some("Mine"));
            assert!(model.problem.is_some());
        }
        send(
            &mut theme,
            Message::Read(Some(("big.css".to_owned(), Err(FileError::TooLarge)))),
        );
        assert_eq!(
            theme.model().problem.as_deref(),
            Some("The file is too large.")
        );
        assert_eq!(store.told(), []);
        send(&mut theme, Message::Enable(true));
        assert_eq!(theme.model().problem, None);
    }

    #[test]
    fn a_theme_turned_off_or_removed_gives_the_base_theme_back() {
        let (mut theme, store) = started(Some(saved(CSS)));
        assert_ne!(theme.theme(), Theme::DARK);
        send(&mut theme, Message::Enable(false));
        assert_eq!(theme.theme(), Theme::DARK);
        assert_eq!(theme.model().report, None);
        send(&mut theme, Message::Enable(true));
        assert_ne!(theme.theme(), Theme::DARK);
        send(&mut theme, Message::Remove);
        assert_eq!(theme.theme(), Theme::DARK);
        assert_eq!(theme.model(), Model::default());

        // The first save is still running: one more follows it, with the last state.
        let off = About {
            enabled: false,
            ..saved(CSS).about
        };
        assert_eq!(store.told(), [Write::About(off)]);
        finish_save(&mut theme, Ok(()));
        assert_eq!(store.told(), [Write::All(None)]);
        finish_save(&mut theme, Ok(()));
        assert_eq!(store.told(), []);
    }

    #[test]
    fn a_resize_compiles_only_a_theme_that_looks_different_then() {
        let narrow = Surroundings {
            viewport: Size::new(800.0, 720.0),
            ..OVER
        };
        let responsive = format!("{CSS} @media (max-width: 840px) {{ {CSS_BLUE} }}");
        for (css, changes) in [(CSS, false), (&*responsive, true)] {
            let (mut theme, _) = started(Some(saved(css)));
            let wide = theme.theme();
            drop(theme.resized(narrow.viewport));
            assert_eq!(theme.resizing, changes);
            assert_eq!(theme.theme(), wide);

            send(&mut theme, Message::Resized);
            assert!(!theme.resizing);
            assert_eq!(theme.follow(narrow) != wide, changes);
            drop(theme.resized(narrow.viewport));
            assert!(!theme.resizing);
        }
    }

    #[test]
    fn a_theme_that_is_off_is_not_even_parsed() {
        let mut off = saved(OPTIONS);
        off.about.enabled = false;
        let options = BTreeMap::from([("--round".to_owned(), "9px".to_owned())]);
        off.about.options.clone_from(&options);
        for turn_on in [Message::Enable(true), read("again.css", OPTIONS.as_bytes())] {
            let (mut theme, _) = started(Some(off.clone()));
            assert!(theme.sheet.is_none() && theme.worn.is_none());
            send(&mut theme, turn_on);
            assert!(theme.worn.is_some());
            assert_eq!(theme.saved.as_ref().unwrap().about.options, options);
        }
    }

    #[test]
    fn what_was_not_saved_is_saved_with_the_next_change() {
        let (mut theme, store) = started(None);
        send(&mut theme, read("Mine.css", CSS.as_bytes()));
        assert_eq!(store.told(), [Write::All(Some(saved(CSS)))]);
        finish_save(&mut theme, Err(FileError::Unsupported));
        assert_eq!(store.told(), []);
        assert!(theme.model().problem.is_some());

        send(&mut theme, Message::Enable(true));
        assert_eq!(store.told(), [Write::All(Some(saved(CSS)))]);
        finish_save(&mut theme, Ok(()));
        send(&mut theme, Message::Enable(true));
        assert_eq!(store.told(), [Write::About(saved(CSS).about)]);
    }

    #[test]
    fn a_successful_retry_clears_only_its_save_error() {
        let mut old = saved(CSS);
        old.pictures[0] = Some(PNG.to_vec().into());
        let (mut theme, store) = started(Some(old.clone()));
        send(&mut theme, read("Replacement.css", OPTIONS.as_bytes()));
        let mut replacement = saved(OPTIONS);
        replacement.about.name = "Replacement".to_owned();
        replacement.pictures = old.pictures;
        assert_eq!(store.told(), [Write::All(Some(replacement.clone()))]);
        let failed = theme.saving.unwrap().0;
        finish_save(&mut theme, Err(FileError::Unsupported));
        assert_eq!(store.told(), []);
        let warning = "The theme could not be saved.";
        assert_eq!(theme.model().problem.as_deref(), Some(warning));

        send(&mut theme, set("--round", "9px"));
        replacement
            .about
            .options
            .insert("--round".to_owned(), "9px".to_owned());
        assert_eq!(store.told(), [Write::All(Some(replacement.clone()))]);
        let retry = theme.saving.unwrap().0;
        assert_ne!(failed, retry);

        // A newer change waits for the retry. A stale answer cannot consume the
        // current save, clear its warning, or start the queued write.
        send(&mut theme, set("--round", "8px"));
        send(
            &mut theme,
            Message::Saved {
                version: failed,
                result: Ok(()),
            },
        );
        assert_eq!(theme.saving.unwrap().0, retry);
        assert!(theme.save_again);
        assert_eq!(theme.model().problem.as_deref(), Some(warning));
        assert_eq!(store.told(), []);

        // The failed All write has now succeeded; a newer About write follows.
        finish_save(&mut theme, Ok(()));
        replacement
            .about
            .options
            .insert("--round".to_owned(), "8px".to_owned());
        assert_eq!(theme.model().problem, None);
        assert_eq!(store.told(), [Write::About(replacement.about.clone())]);
        finish_save(&mut theme, Ok(()));
        send(
            &mut theme,
            Message::Saved {
                version: retry,
                result: Err(FileError::Unsupported),
            },
        );
        assert!(theme.saving.is_none() && theme.unsaved.is_none());
        assert_eq!(theme.model().problem, None);
        assert_eq!(store.told(), []);
        assert_eq!(theme.saved.as_ref(), Some(&replacement));
    }

    #[test]
    fn a_retry_saving_successfully_does_not_hide_a_newer_action_error() {
        let errors = [
            (
                read("Bad.css", b"\xff\xfe"),
                "The file is not UTF-8 text, so it cannot be a theme.",
            ),
            (
                Message::Read(Some(("big.css".to_owned(), Err(FileError::TooLarge)))),
                "The file is too large.",
            ),
            (
                Message::Downloaded {
                    layer: Layer::Wallpaper,
                    number: 1,
                    read: Err(DownloadError::Failed),
                },
                "The picture was not downloaded. Check your connection and try again.",
            ),
        ];
        for (message, problem) in errors {
            let (mut theme, store) = started(Some(saved(CSS)));
            send(&mut theme, read("Replacement.css", OPTIONS.as_bytes()));
            store.told();
            finish_save(&mut theme, Err(FileError::Unsupported));
            send(&mut theme, set("--round", "9px"));
            let pending = theme.saved.clone();
            assert_eq!(store.told(), [Write::All(pending.clone())]);

            // A synthetic download already in flight, with no network or media access.
            if matches!(&message, Message::Downloaded { .. }) {
                theme.downloading[0] = Some(1);
            }
            send(&mut theme, message);
            let both = format!("{problem}\nThe theme could not be saved.");
            assert_eq!(theme.model().problem.as_deref(), Some(both.as_str()));
            assert_eq!(theme.saved, pending);
            assert_eq!(store.told(), []);
            finish_save(&mut theme, Ok(()));
            assert_eq!(theme.model().problem.as_deref(), Some(problem));
            assert_eq!(theme.saved, pending);
            assert_eq!(store.told(), []);
        }
    }

    #[test]
    fn without_its_files_a_theme_can_only_be_turned_off_or_removed() {
        let about = saved(CSS).about;
        for why in [Without::Asked, Without::Crashed] {
            let (mut theme, store) = starting(Start::Without {
                why,
                about: Ok(Some(about.clone())),
            });
            let recovery = theme.model();
            assert_eq!((recovery.without, recovery.enabled), (Some(why), true));
            assert!(recovery.removable && recovery.fonts.is_none());
            for message in [
                read("other.css", CSS.as_bytes()),
                Message::PictureRead(Layer::Wallpaper, Some(Ok(PNG.to_vec().into()))),
                Message::ForgetPicture(Layer::Wallpaper),
                Message::ForgetFonts,
                Message::ResetOptions,
            ] {
                send(&mut theme, message);
            }
            assert_eq!(theme.model(), recovery);
            assert_eq!(store.told(), []);

            // Nothing but this is written: the files were not read.
            send(&mut theme, Message::Enable(false));
            let off = About {
                enabled: false,
                ..about.clone()
            };
            assert_eq!(store.told(), [Write::About(off)]);
            finish_save(&mut theme, Ok(()));
            send(&mut theme, Message::Enable(true));
            assert_eq!(theme.theme(), Theme::DARK);
            finish_save(&mut theme, Ok(()));
            store.told();

            send(&mut theme, Message::Remove);
            assert_eq!(store.told(), [Write::All(None)]);
            assert_eq!(theme.model(), Model::default());
            send(&mut theme, read("other.css", CSS.as_bytes()));
            assert_ne!(theme.theme(), Theme::DARK);
        }
        let (theme, _) = starting(Start::Without {
            why: Without::Asked,
            about: Ok(None),
        });
        assert_eq!(theme.model(), Model::default());
    }

    #[test]
    fn a_theme_that_cannot_be_read_is_removed_or_replaced() {
        let damaged = || Err(FileError::Io("cut short".to_owned()));
        let (mut theme, store) = starting(Start::With(damaged()));
        let model = theme.model();
        assert!(model.removable && model.name.is_none() && model.problem.is_some());
        send(&mut theme, Message::Enable(true));
        assert_eq!(store.told(), []);
        send(&mut theme, Message::Remove);
        assert_eq!(store.told(), [Write::All(None)]);
        assert_eq!(theme.model(), Model::default());

        let (mut theme, _) = starting(Start::With(damaged()));
        send(&mut theme, read("new.css", CSS.as_bytes()));
        assert_eq!(theme.model().problem, None);
        assert_ne!(theme.theme(), Theme::DARK);

        let (theme, _) = starting(Start::Without {
            why: Without::Crashed,
            about: damaged().map(|_: Option<SavedTheme>| None),
        });
        assert!(theme.model().removable);
    }

    #[test]
    fn a_theme_follows_the_base_theme() {
        let (mut theme, _) = started(Some(saved(CSS)));
        let dark = theme.theme();
        assert_eq!(theme.follow(OVER), dark);
        let light = theme.follow(Surroundings {
            base: Theme::LIGHT,
            ..OVER
        });
        assert_eq!(light.id(), Theme::LIGHT.id());
        assert_eq!(
            light.colors().background_primary,
            dark.colors().background_primary
        );
    }

    #[test]
    fn only_the_last_picture_chosen_is_shown() {
        let (mut theme, store) = started(Some(saved(CSS)));
        drop(theme.prepare_pictures());
        let file = |theme: &UserTheme| {
            let pictures = theme.model().pictures;
            assert_eq!(pictures.len(), 1);
            assert_eq!(pictures[0].layer, Layer::Wallpaper);
            pictures[0].file
        };
        assert_eq!(file(&theme), PictureFile::Missing);

        send(&mut theme, chosen(b"first"));
        let first = tried(&theme);
        send(&mut theme, chosen(b"second"));
        let second = tried(&theme);
        assert_eq!(file(&theme), PictureFile::Missing);
        assert!(theme.model().pictures[0].checking);
        send(&mut theme, answer(first, Some(still())));
        assert_eq!(theme.pictures(), None);
        assert_eq!(store.told(), []);
        send(&mut theme, answer(second, Some(still())));
        assert_eq!(theme.picture(0).unwrap().as_slice(), b"second");
        assert_eq!(theme.pictures(), Some([Some(still()), None]));
        assert_eq!(store.told().len(), 1);

        // Another version of the theme keeps the picture and does not decode it again.
        send(&mut theme, read("v2.css", CSS.as_bytes()));
        assert_eq!(theme.pictures[0].request.version, second);
        send(&mut theme, Message::ForgetPicture(Layer::Wallpaper));
        assert_eq!(file(&theme), PictureFile::Missing);
        assert_eq!(theme.pictures(), None);
    }

    #[test]
    fn a_kept_picture_that_cannot_be_shown_is_told_apart() {
        let mut broken = saved(CSS);
        broken.pictures[0] = Some(b"broken".to_vec().into());
        let (mut theme, _) = started(Some(broken));
        drop(theme.prepare_pictures());
        let version = theme.pictures[0].request.version;
        send(&mut theme, answer(version, None));
        assert_eq!(theme.model().pictures[0].file, PictureFile::Unreadable);
    }

    #[test]
    fn a_file_that_shows_nothing_leaves_the_picture_there_was() {
        let mut theme = saved(CSS);
        theme.pictures[0] = Some(PNG.to_vec().into());
        let (mut theme, store) = started(Some(theme));
        drop(theme.prepare_pictures());
        let version = theme.pictures[0].request.version;
        send(&mut theme, answer(version, Some(still())));

        send(&mut theme, chosen(b"broken"));
        assert_eq!(theme.pictures(), Some([Some(still()), None]));
        let version = tried(&theme);
        send(&mut theme, answer(version, None));
        assert_eq!(theme.pictures(), Some([Some(still()), None]));
        assert_eq!(theme.picture(0).unwrap().as_slice(), PNG);
        let model = theme.model();
        assert!(!model.pictures[0].checking);
        assert_eq!(model.pictures[0].file, PictureFile::Chosen);
        assert!(model.problem.unwrap().ends_with("The one before stays."));
        assert_eq!(store.told(), []);

        // Neither is one still being opened when it is no longer wanted.
        for (unwanted, kept) in [
            (Message::ForgetPicture(Layer::Wallpaper), Some(None)),
            (Message::Remove, None),
        ] {
            send(&mut theme, chosen(b"late"));
            let version = tried(&theme);
            send(&mut theme, unwanted);
            send(&mut theme, answer(version, Some(still())));
            assert_eq!(theme.pictures(), None);
            let picture = theme.saved.as_ref().map(|saved| saved.pictures[0].clone());
            assert_eq!(picture, kept);
        }
    }

    fn chosen(bytes: &[u8]) -> Message {
        Message::PictureRead(Layer::Wallpaper, Some(Ok(bytes.to_vec().into())))
    }

    /// The request for the file being tried as the wallpaper.
    fn tried(theme: &UserTheme) -> u32 {
        theme.pictures[0]
            .candidate
            .as_ref()
            .unwrap()
            .request
            .version
    }

    fn answer(version: u32, backdrop: Option<Backdrop>) -> Message {
        outcome(version, backdrop.ok_or(NotShown::NoPicture))
    }

    fn outcome(version: u32, backdrop: Result<Backdrop, NotShown>) -> Message {
        Message::Prepared {
            layer: Layer::Wallpaper,
            version,
            backdrop,
        }
    }

    /// A picture that is always the same one.
    fn still() -> Backdrop {
        static STILL: std::sync::LazyLock<Backdrop> = std::sync::LazyLock::new(|| {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(1, 1)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let sheet = theme_css::Theme::parse(CSS).unwrap();
            let skin = Skin::new(&sheet, Theme::DARK, OVER.viewport, false).unwrap();
            let look = Look::of(&skin, Layer::Wallpaper).unwrap();
            Backdrop::Still(wallpaper::prepare(png.get_ref(), look).unwrap())
        });
        STILL.clone()
    }

    fn downloaded(number: u32, read: Result<&[u8], DownloadError>) -> Message {
        Message::Downloaded {
            layer: Layer::Wallpaper,
            number,
            read: read.map(|bytes| bytes.to_vec().into()),
        }
    }

    #[test]
    fn superseded_queued_preparation_does_not_own_its_file() {
        let sheet = theme_css::Theme::parse(CSS).unwrap();
        let skin = Skin::new(&sheet, Theme::DARK, OVER.viewport, false).unwrap();
        let preparation = Arc::new(Preparation {
            file: vec![0; 1024].into(),
            look: Look::of(&skin, Layer::Wallpaper).unwrap(),
            layer: Layer::Wallpaper,
        });
        let queued = Arc::downgrade(&preparation);
        let request = Request {
            version: 1,
            work: Some(Arc::clone(&preparation)),
        };
        drop(preparation);

        // Replacing the current request drops its only strong owner. A queued worker keeps
        // only `queued`, so the file is released before that worker reaches the mutex.
        drop(request);
        assert!(queued.upgrade().is_none());
    }

    #[test]
    fn a_picture_is_downloaded_once_for_each_press() {
        let (mut theme, outside) = connected(CSS);
        send(&mut theme, read("again.css", CSS.as_bytes()));
        send(&mut theme, Message::Enable(true));
        assert_eq!(outside.told(), Vec::<String>::new());
        let picture = |theme: &UserTheme| theme.model().pictures.remove(0);
        assert_eq!(picture(&theme).host.as_deref(), Some("a.example"));

        send(&mut theme, Message::Download(Layer::Wallpaper));
        send(&mut theme, Message::Download(Layer::Wallpaper));
        assert_eq!(outside.told(), ["https://a.example/b.png"]);
        assert!(picture(&theme).downloading);
        send(&mut theme, downloaded(1, Ok(PNG)));
        assert!(!picture(&theme).downloading && picture(&theme).checking);
        let version = tried(&theme);
        send(&mut theme, answer(version, Some(still())));
        assert_eq!(theme.picture(0).unwrap().as_slice(), PNG);

        // What is no picture leaves the one there was.
        for bad in [
            Ok(&b"<!doctype html>"[..]),
            Err(DownloadError::Status(404)),
            Err(DownloadError::Refused),
        ] {
            send(&mut theme, Message::Download(Layer::Wallpaper));
            let number = theme.downloaded;
            send(&mut theme, downloaded(number, bad));
            assert!(theme.model().problem.is_some());
            assert_eq!(theme.picture(0).unwrap().as_slice(), PNG);
        }

        // An answer nobody waits for any more is dropped.
        send(&mut theme, Message::Download(Layer::Wallpaper));
        send(&mut theme, Message::ForgetPicture(Layer::Wallpaper));
        let number = theme.downloaded;
        send(&mut theme, downloaded(number, Ok(PNG)));
        assert_eq!(picture(&theme).file, PictureFile::Missing);
    }

    #[test]
    fn typed_wallpaper_is_private_and_only_downloaded_on_request() {
        let (mut theme, outside) = connected("body {color:white}");
        let typed = |value: &str| Message::AddressChanged(Address(value.to_owned()));
        send(&mut theme, typed("http://localhost/test"));
        send(&mut theme, Message::Download(Layer::Wallpaper));
        assert!(outside.told().is_empty());
        let url = "https://images.example.invalid/clip.gif?private=42";
        send(&mut theme, typed(url));
        assert_eq!(
            theme.model().pictures[0].host.as_deref(),
            Some("images.example.invalid")
        );
        assert!(!format!("{:?}", theme.model()).contains("private=42"));
        assert!(outside.told().is_empty());
        send(&mut theme, Message::Download(Layer::Wallpaper));
        assert_eq!(outside.told(), [url]);
    }

    #[test]
    fn luna_preset_keeps_the_import_and_reopens_without_it() {
        let (mut theme, _) = started(Some(saved(CSS)));
        send(&mut theme, Message::SelectPreset(true));
        assert!(theme.is_worn() && theme.model().preset);
        assert_eq!(theme.saved.as_ref().unwrap().css.as_ref(), CSS);
        send(&mut theme, Message::SelectPreset(false));
        assert!(theme.is_worn() && !theme.model().preset);
        let (mut fresh, _) = started(None);
        send(&mut fresh, Message::SelectPreset(true));
        let (restored, _) = started(fresh.saved);
        assert!(restored.is_worn() && restored.model().preset && !restored.model().has_import);
        assert_eq!(restored.model().name.as_deref(), Some(PRESET_NAME));
        assert!(!PRESET_CSS.contains("https://"));
        assert!(!PRESET_CSS.contains("http://"));
        assert!(!PRESET_CSS.contains("file://"));
        assert!(restored.address(Layer::Wallpaper).is_none());
        assert!(restored.address(Layer::Overlay).is_none());
        assert!(restored.look(Layer::Wallpaper).is_some());
        assert!(restored.look(Layer::Overlay).is_some());
    }

    #[test]
    fn only_a_plain_web_address_is_offered() {
        for address in [
            "http://a.example/b.png",
            "https://127.0.0.1/b.png",
            "https://[::1]/b.png",
            "https://a.example:8443/b.png",
            "https://me:secret@a.example/b.png",
            "file:///c:/b.png",
            "b.png",
            "data:image/png;base64,AAAA",
        ] {
            let css = format!("body::before {{ content: ''; background: url('{address}') }}");
            let (mut theme, outside) = connected(&css);
            assert_eq!(theme.model().pictures[0].host, None, "{address}");
            send(&mut theme, Message::Download(Layer::Wallpaper));
            assert_eq!(outside.told(), Vec::<String>::new(), "{address}");
        }
    }

    #[test]
    fn a_video_plays_only_while_the_theme_shows_it_to_somebody() {
        let (mut theme, player) = connected(CSS);
        theme.watch(false);
        theme.watch(true);
        assert_eq!(player.told(), Vec::<String>::new());
        send(&mut theme, chosen(WEBM));
        assert_eq!(player.told(), ["open 8 true"]);
        let version = tried(&theme);
        send(&mut theme, answer(version, Some(Backdrop::Video)));
        assert_eq!(theme.pictures(), Some([Some(Backdrop::Video), None]));
        assert!(theme.moving_video());

        theme.watch(false);
        assert!(!theme.moving_video());
        theme.watch(false);
        theme.watch(true);
        assert!(theme.moving_video());
        theme.follow(Surroundings {
            reduced_motion: true,
            ..OVER
        });
        assert_eq!(player.told(), ["play false", "play true", "play false"]);
        assert!(!theme.moving_video());
        theme.follow(OVER);
        assert_eq!(player.told(), ["play true"]);
        assert!(theme.moving_video());

        // Another look of the same file does not open it again.
        let blurred = CSS.replace("content: ''", "content: ''; filter: blur(2px)");
        send(&mut theme, read("v2.css", blurred.as_bytes()));
        assert_eq!(player.told(), Vec::<String>::new());
        assert_eq!(theme.pictures(), Some([Some(Backdrop::Video), None]));

        send(&mut theme, Message::Enable(false));
        assert_eq!(player.told(), ["close"]);
        assert_eq!(theme.pictures(), None);
        assert!(!theme.moving_video());
        send(&mut theme, Message::Enable(true));
        assert_eq!(player.told(), ["open 8 true"]);
        let version = theme.pictures[0].request.version;
        send(&mut theme, answer(version, Some(Backdrop::Video)));
        send(&mut theme, chosen(PNG));
        assert_eq!(player.told(), Vec::<String>::new());
        let version = tried(&theme);
        send(&mut theme, answer(version, Some(still())));
        assert_eq!(player.told(), ["close"]);
        assert_eq!(theme.pictures(), Some([Some(still()), None]));
    }

    #[test]
    fn a_video_that_gives_way_in_vain_is_opened_again() {
        let (mut theme, player) = connected(CSS);
        send(&mut theme, chosen(WEBM));
        let version = tried(&theme);
        send(&mut theme, answer(version, Some(Backdrop::Video)));
        player.told();

        // The player keeps the one it shows while the other shows nothing.
        let other = [WEBM, b"other"].concat();
        send(&mut theme, chosen(&other));
        let version = tried(&theme);
        send(&mut theme, answer(version, None));
        assert_eq!(player.told(), ["open 13 true"]);

        // It may show the other one already when a picture is chosen instead of it.
        send(&mut theme, chosen(&other));
        send(&mut theme, chosen(PNG));
        assert_eq!(player.told(), ["open 13 true", "open 8 true"]);
        let version = tried(&theme);
        send(&mut theme, answer(version, None));
        assert_eq!(player.told(), Vec::<String>::new());

        // And the other's answer is waited for when it is tried once more.
        send(&mut theme, chosen(&other));
        send(&mut theme, chosen(&other));
        assert_eq!(player.told(), ["open 13 true", "open 13 true"]);
        let version = tried(&theme);
        send(&mut theme, answer(version, None));
        assert_eq!(player.told(), ["open 8 true"]);
        assert_eq!(theme.pictures(), Some([Some(Backdrop::Video), None]));

        send(&mut theme, chosen(&other));
        send(&mut theme, Message::Enable(false));
        assert_eq!(player.told(), ["open 13 true", "close"]);
    }

    /// With `WEBM` kept and shown, an option set, and all of it saved.
    fn showing_a_video() -> (UserTheme, Arc<Outside>) {
        let (mut theme, player) = connected(CSS);
        send(&mut theme, chosen(WEBM));
        let version = tried(&theme);
        send(&mut theme, answer(version, Some(Backdrop::Video)));
        send(&mut theme, Message::SidebarResized(365));
        finish_save(&mut theme, Ok(()));
        finish_save(&mut theme, Ok(()));
        assert!(theme.saving.is_none() && theme.unsaved.is_none());
        player.told();
        (theme, player)
    }

    #[test]
    fn a_refused_video_leaves_what_is_shown_and_saved() {
        let (mut theme, player) = showing_a_video();
        let before = theme.saved.clone();
        send(&mut theme, chosen(&[WEBM, b"other"].concat()));
        let version = tried(&theme);
        send(&mut theme, outcome(version, Err(NotShown::Busy)));

        assert_eq!(player.told(), ["open 13 true"]);
        assert_eq!(theme.pictures(), Some([Some(Backdrop::Video), None]));
        assert!(theme.moving_video());
        assert_eq!(theme.saved, before);
        assert!(theme.saving.is_none() && theme.unsaved.is_none());
        let model = theme.model();
        assert!(!model.pictures[0].checking);
        assert_eq!(model.pictures[0].file, PictureFile::Chosen);
        assert_eq!(
            model.problem,
            Some(format!("{TOO_MANY_WAIT} The one before stays."))
        );
    }

    #[test]
    fn a_kept_video_refused_when_opened_again_stays_and_is_asked_for_again() {
        let (mut theme, player) = showing_a_video();
        let before = theme.saved.clone();
        // The player may show the other one already when a picture is chosen instead of it.
        send(&mut theme, chosen(&[WEBM, b"other"].concat()));
        send(&mut theme, chosen(PNG));
        assert_eq!(player.told(), ["open 13 true", "open 8 true"]);

        let refused = theme.pictures[0].request.version;
        send(&mut theme, outcome(refused, Err(NotShown::Busy)));
        assert_eq!(player.told(), Vec::<String>::new());
        send(&mut theme, Message::Retry);
        assert_eq!(player.told(), ["open 8 true"]);
        let again = theme.pictures[0].request.version;
        assert_ne!(again, refused);
        for (version, backdrop) in [
            (refused, Err(NotShown::NoPicture)),
            (again, Ok(Backdrop::Video)),
        ] {
            send(&mut theme, outcome(version, backdrop));
            assert_eq!(theme.pictures(), Some([Some(Backdrop::Video), None]));
            assert_eq!(theme.saved, before);
            let model = theme.model();
            assert_eq!(model.pictures[0].file, PictureFile::Chosen);
            assert_eq!(model.problem, None);
            assert_eq!(player.told(), Vec::<String>::new());
        }
    }

    /// A timer starts only where `retry` goes from `None` to a request.
    #[test]
    fn refusals_share_one_timer_that_only_asks_for_what_is_still_wanted() {
        let nothing = Vec::<String>::new();
        let kept = |theme: &UserTheme| theme.pictures[0].request.version;
        let (mut theme, player) = showing_a_video();
        let before = theme.saved.clone();
        let other = [WEBM, b"other"].concat();

        // New files are refused at once, without a timer.
        for _ in 0..3 {
            send(&mut theme, chosen(&other));
            let version = tried(&theme);
            send(&mut theme, outcome(version, Err(NotShown::Busy)));
            assert_eq!(player.told(), ["open 13 true"]);
            let notice = format!("{TOO_MANY_WAIT} The one before stays.");
            assert_eq!(theme.model().problem, Some(notice));
            assert_eq!(theme.retry, None);
        }

        // A file given up means that the kept one is opened again; its refusals share a timer.
        let mut refused = Vec::new();
        for _ in 0..3 {
            send(&mut theme, chosen(&other));
            send(&mut theme, chosen(&other));
            let version = tried(&theme);
            send(&mut theme, outcome(version, Err(NotShown::Busy)));
            assert_eq!(
                player.told(),
                ["open 13 true", "open 13 true", "open 8 true"]
            );
            assert_eq!(theme.retry, refused.last().copied());
            let version = kept(&theme);
            send(&mut theme, outcome(version, Err(NotShown::Busy)));
            assert_eq!(theme.retry, Some(version));
            refused.push(version);
            assert_eq!(player.told(), nothing);
            assert_eq!(theme.pictures(), Some([Some(Backdrop::Video), None]));
            assert_eq!(theme.saved, before);
        }
        // A late refusal of a replaced request is not noted.
        send(&mut theme, outcome(refused[0], Err(NotShown::Busy)));
        assert_eq!(theme.retry, refused.last().copied());

        send(&mut theme, Message::Retry);
        assert_eq!(player.told(), ["open 8 true"]);
        assert!(theme.retry.is_none() && !refused.contains(&kept(&theme)));

        // Turned off while the timer runs.
        let version = kept(&theme);
        send(&mut theme, outcome(version, Err(NotShown::Busy)));
        assert_eq!(theme.retry, Some(version));
        send(&mut theme, Message::Enable(false));
        assert_eq!(player.told(), ["close"]);
        send(&mut theme, Message::Retry);
        assert_eq!(player.told(), nothing);
        assert!(theme.retry.is_none() && theme.pictures().is_none());

        // Opened again before the timer ends.
        send(&mut theme, Message::Enable(true));
        let version = kept(&theme);
        send(&mut theme, outcome(version, Err(NotShown::Busy)));
        send(&mut theme, Message::Enable(false));
        send(&mut theme, Message::Enable(true));
        let version = kept(&theme);
        send(&mut theme, outcome(version, Ok(Backdrop::Video)));
        assert_eq!(player.told(), ["open 8 true", "close", "open 8 true"]);
        send(&mut theme, Message::Retry);
        assert_eq!(player.told(), nothing);
        assert!(theme.retry.is_none() && kept(&theme) == version);
        assert_eq!(theme.pictures(), Some([Some(Backdrop::Video), None]));

        // Another file takes its place while the timer runs.
        send(&mut theme, Message::Enable(false));
        send(&mut theme, Message::Enable(true));
        let version = kept(&theme);
        send(&mut theme, outcome(version, Err(NotShown::Busy)));
        send(&mut theme, chosen(PNG));
        let version = tried(&theme);
        send(&mut theme, answer(version, Some(still())));
        assert_eq!(player.told(), ["close", "open 8 true", "close"]);
        send(&mut theme, Message::Retry);
        assert_eq!(player.told(), nothing);
        assert!(theme.retry.is_none() && kept(&theme) == version);
        assert_eq!(theme.pictures(), Some([Some(still()), None]));
    }

    #[test]
    fn a_late_answer_changes_nothing_once_the_theme_or_the_file_is_another() {
        let (mut theme, player) = showing_a_video();
        let mut late = vec![theme.pictures[0].request.version];
        send(&mut theme, Message::Enable(false));
        send(&mut theme, Message::Enable(true));
        late.push(theme.pictures[0].request.version);
        send(&mut theme, Message::Enable(false));
        send(&mut theme, Message::SelectPreset(true));
        send(&mut theme, chosen(&[WEBM, b"other"].concat()));
        late.push(tried(&theme));
        send(&mut theme, chosen(PNG));
        late.push(theme.pictures[0].request.version);
        let version = tried(&theme);
        send(&mut theme, answer(version, Some(still())));

        let now = theme.saved.clone();
        player.told();
        for version in late {
            for backdrop in [
                Ok(Backdrop::Video),
                Err(NotShown::NoPicture),
                Err(NotShown::Busy),
                Err(NotShown::Closed),
            ] {
                send(&mut theme, outcome(version, backdrop));
                assert_eq!(theme.pictures(), Some([Some(still()), None]));
                assert_eq!(theme.saved, now);
                assert_eq!(theme.model().problem, None);
                assert_eq!(player.told(), Vec::<String>::new());
            }
        }
    }

    #[test]
    fn a_player_that_does_not_run_is_not_blamed_on_the_file() {
        let (mut theme, _) = connected(CSS);
        send(&mut theme, chosen(WEBM));
        let version = tried(&theme);
        send(&mut theme, outcome(version, Err(NotShown::Closed)));
        let model = theme.model();
        assert_eq!(model.problem.as_deref(), Some(NOT_RUNNING));
        assert_eq!(model.pictures[0].file, PictureFile::Missing);

        let (mut theme, player) = showing_a_video();
        send(&mut theme, Message::Enable(false));
        send(&mut theme, Message::Enable(true));
        let version = theme.pictures[0].request.version;
        send(&mut theme, outcome(version, Err(NotShown::Closed)));
        let model = theme.model();
        assert_eq!(model.problem.as_deref(), Some(NOT_RUNNING));
        assert_eq!(model.pictures[0].file, PictureFile::Chosen);
        assert_eq!(theme.pictures(), None);
        // It is not asked for again.
        assert_eq!(player.told(), ["close", "open 8 true"]);
    }

    const OPTIONS: &str = "
        @property --Side { syntax: 'left | right'; inherits: true; initial-value: left }
        body { container-name: body; --round: 4px; --Side: left; --idle: 3px }
        [class*='GuildNavbar.module__guildNavbarContainer_'] { border-radius: var(--round) }
        @container body style(--Side: right) {
            [class*='GuildNavbar.module__guildNavbarContainer_'] { background: #102030 }
        }";

    fn set(name: &str, css: &str) -> Message {
        Message::SetOption {
            name: name.to_owned(),
            css: css.to_owned(),
        }
    }

    #[test]
    fn an_option_changes_the_theme_until_it_is_reset() {
        let (mut theme, store) = started(Some(saved(OPTIONS)));
        let shown = |theme: &UserTheme| {
            let settings = theme.model().settings.into_iter();
            settings
                .map(|setting| format!("{} {}", setting.name, setting.value))
                .collect::<Vec<_>>()
        };
        let radius = |theme: &UserTheme| {
            let skin = &theme.worn.as_ref().unwrap().skin;
            let corners = skin.style(Part::GuildNavbar, States::NONE).border_radius;
            corners[0].map(|corner| corner.px)
        };
        assert_eq!(shown(&theme), ["--round 4px", "--Side left"]);
        assert!(!theme.model().settings_changed);

        let slide = |css: &str| Message::SlideOption {
            name: "--round".to_owned(),
            css: css.to_owned(),
        };
        send(&mut theme, slide("9px"));
        assert_eq!(shown(&theme)[0], "--round 9px");
        assert_eq!(radius(&theme), Some(4.0));
        assert_eq!(store.told(), []);
        send(&mut theme, Message::SlidOption);
        assert_eq!(radius(&theme), Some(9.0));
        send(&mut theme, set("--Side", "right"));
        send(&mut theme, set("--Side", "up"));
        assert_eq!(shown(&theme), ["--round 9px", "--Side right"]);
        let options = |theme: &UserTheme| theme.saved.as_ref().unwrap().about.options.clone();
        assert_eq!(options(&theme).len(), 2);

        // Another version of the theme keeps what it did not change itself.
        let changed = OPTIONS.replace("--round: 4px", "--round: 5px");
        send(&mut theme, read("v2.css", changed.as_bytes()));
        assert_eq!(shown(&theme), ["--round 5px", "--Side right"]);
        send(&mut theme, set("--Side", "left"));
        assert!(options(&theme).is_empty());

        send(&mut theme, set("--round", "7px"));
        assert!(theme.model().settings_changed);
        send(&mut theme, Message::ResetOptions);
        assert_eq!(radius(&theme), Some(5.0));
        assert!(!theme.model().settings_changed);
    }

    /// Capture the actual About write from the fake store, then finish that save before
    /// the next action. No stylesheet/media files are opened or rewritten.
    fn saved_about(theme: &mut UserTheme, store: &Kept, message: Message) -> About {
        send(theme, message);
        let written = store.told();
        let [Write::About(about)] = written.as_slice() else {
            panic!("expected one about-only save")
        };
        let about = about.clone();
        finish_save(theme, Ok(()));
        assert!(store.told().is_empty());
        about
    }

    #[test]
    fn resetting_preset_options_preserves_dormant_import_edits_and_assets() {
        let mut original = saved(OPTIONS);
        original.pictures[0] = Some(PNG.to_vec().into());
        original.pictures[1] = Some(PNG.to_vec().into());
        original
            .about
            .options
            .insert("--unknown-legacy".to_owned(), "7px".to_owned());
        let (mut theme, store) = started(Some(original.clone()));
        let radius = |theme: &UserTheme| {
            let skin = &theme.worn.as_ref().unwrap().skin;
            skin.style(Part::GuildNavbar, States::NONE).border_radius[0].map(|corner| corner.px)
        };
        assert_eq!(radius(&theme), Some(4.0));
        assert!(!theme.model().settings_changed);
        let _ = saved_about(&mut theme, &store, set("--round", "9px"));
        assert_eq!(radius(&theme), Some(9.0));
        assert!(theme.model().settings_changed);

        let _ = saved_about(&mut theme, &store, Message::SelectPreset(true));
        assert!(theme.is_worn() && theme.model().preset);
        assert!(!theme.worn.as_ref().unwrap().declares_option("--round"));
        assert!(!theme.model().settings_changed, "dormant import is not a preset edit");

        // A delayed/direct reset event is harmless to the dormant import too.
        let about = saved_about(&mut theme, &store, Message::ResetOptions);
        assert_eq!(about.options.get("--round").map(String::as_str), Some("9px"));
        assert!(!theme.model().settings_changed);

        // Change a real declaration in the bundled preset, then reset it.
        let option = theme
            .sheet
            .as_ref()
            .unwrap()
            .options()
            .into_iter()
            .find(|option| option.name == "--SquareAvatars")
            .expect("bundled option");
        let default = option.value.to_string();
        let changed = if default == "on" { "off" } else { "on" };
        let about = saved_about(&mut theme, &store, set(&option.name, changed));
        assert_eq!(about.options.get(&option.name).map(String::as_str), Some(changed));
        assert!(theme.model().settings_changed);
        let about = saved_about(&mut theme, &store, Message::ResetOptions);
        assert!(!about.options.contains_key(&option.name));
        assert_eq!(about.options.get("--round").map(String::as_str), Some("9px"));
        assert_eq!(
            about.options.get("--unknown-legacy").map(String::as_str),
            Some("7px")
        );
        assert!(!theme.model().settings_changed);

        let about = saved_about(&mut theme, &store, Message::SelectPreset(false));
        assert_eq!(radius(&theme), Some(9.0));
        assert_eq!(theme.saved.as_ref().unwrap().css.as_ref(), OPTIONS);
        assert_eq!(theme.saved.as_ref().unwrap().pictures, original.pictures);
        // Reconstruct the restart from the actual metadata write and untouched saved assets.
        let (mut restarted, restarted_store) = started(Some(SavedTheme {
            about,
            ..original.clone()
        }));
        assert!(!restarted.model().preset);
        assert_eq!(radius(&restarted), Some(9.0));
        assert_eq!(restarted.saved.as_ref().unwrap().pictures, original.pictures);
        let about = saved_about(&mut restarted, &restarted_store, Message::ResetOptions);
        assert_eq!(radius(&restarted), Some(4.0));
        assert!(!about.options.contains_key("--round"));
        assert_eq!(
            about.options.get("--unknown-legacy").map(String::as_str),
            Some("7px")
        );
        assert!(!restarted.model().settings_changed);
        assert_eq!(restarted.saved.as_ref().unwrap().pictures, original.pictures);
    }

    #[test]
    fn resetting_active_declared_options_also_clears_hidden_controls_not_unknown_keys() {
        let mut original = saved(OPTIONS);
        original.about.options.insert("--idle".to_owned(), "8px".to_owned());
        original
            .about
            .options
            .insert("--unknown-legacy".to_owned(), "7px".to_owned());
        let (mut theme, store) = started(Some(original));
        assert!(theme.worn.as_ref().unwrap().declares_option("--idle"));
        assert!(!theme.model().settings.iter().any(|option| option.name == "--idle"));
        assert!(theme.model().settings_changed, "a hidden declared edit is still active");
        let _ = saved_about(&mut theme, &store, Message::SidebarResized(365));
        let _ = saved_about(&mut theme, &store, Message::VoiceChatResized(560));
        let about = saved_about(&mut theme, &store, Message::ResetOptions);
        assert!(!about.options.contains_key("--idle"));
        assert_eq!(
            about.options.get("--unknown-legacy").map(String::as_str),
            Some("7px")
        );
        assert_eq!(about.sidebar_width, None);
        assert_eq!(about.voice_chat_width, None);
        assert!(!theme.model().settings_changed);
    }

    #[test]
    fn nothing_of_a_saved_theme_is_logged() {
        let mut theme = saved("body { color: red }");
        theme.pictures[0] = Some(b"secret".to_vec().into());
        theme.fonts.push(b"secret".to_vec().into());
        let logged = format!("{theme:?}");
        assert!(!logged.contains("Mine") && !logged.contains("red") && !logged.contains("115"));
    }
}
