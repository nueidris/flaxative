//! The emoji picker opened to add a reaction, with a community of dozens of animated custom
//! emoji, keeps every picture it shows (#619).
//!
//! The owner's report: in the reaction picker "all of the icons (or almost all)" flicker and
//! images disappear from all over the app. Each frame here does what the shell does on a
//! hover, a scroll or a snapshot (`App::request_images`): it asks the image store for every
//! URL the screen wants (`media::wanted`), then a fake loader answers every new request
//! with pixels at the size the URL asks for (as the media proxy does) and, for an animated
//! URL, [`FRAMES`] frames. What the frame then draws is what the store holds.
//!
//! Before the fix, the picker's 40 px cells asked for the 240 px rung (225 KiB a frame,
//! ~9 MiB an animated emoji): the visible cells wanted several times the store's 96 MiB, so
//! each new picture evicted others that were on screen, the next frame asked for those again,
//! and so on forever. Now the cells ask for 48 px, as the web picker does, and the store
//! never evicts a picture in view. Nothing here builds a renderer, so this binary runs on
//! every CI runner.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use flaxative_core::chat::PickTarget;
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::images::{
    DEFAULT_MAX_BYTES, Frame, ImageError, ImageLoader, ImageState, Images, LoadedImage, Message,
    Picture,
};
use flaxative_ui::screens::main::expressions::{self, Open, emoji_grid};
use flaxative_ui::screens::main::{self, media};
use flaxative_ui::widgets::emoji::{self as emoji_widget, EmojiRef as WidgetEmoji};
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::futures::future::BoxFuture;
use iced::{Point, Rectangle, Size};
use image::RgbaImage;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const MESSAGE: Snowflake = Snowflake(1_554_260_000_000_000_002);
/// The community's emoji: this many, every other one animated.
const EMOJI: u64 = 72;
const FIRST_EMOJI: u64 = 1_600_000_000_000_000_000;
/// Frames of each animated emoji the fake proxy serves (a typical party parrot has 10, a
/// typical animated emoji 20 to 60).
const FRAMES: usize = 40;
/// Frames stepped; the first two load what is in view.
const STEPS: usize = 30;

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

/// Logged in with the textchat READY, #general open, the community holding [`EMOJI`] custom
/// emoji (half animated) besides its own.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    let mut emojis: Vec<Value> = vec![
        json!({"id": "1554247000000000001", "name": "blobwave", "animated": false}),
        json!({"id": "1554247000000000002", "name": "partyparrot", "animated": true}),
    ];
    emojis.extend((0..EMOJI).map(|n| {
        json!({
            "id": (FIRST_EMOJI + n).to_string(),
            "name": format!("emoji{n}"),
            "animated": n % 2 == 0,
        })
    }));
    let update = json!({
        "op": 0,
        "t": "GUILD_EMOJIS_UPDATE",
        "d": {"guild_id": GUILD.0.to_string(), "emojis": emojis},
    });
    app.apply(CoreEvent::Gateway(dispatch(&update.to_string())));
    app
}

/// Never answers: the test answers loads itself, through [`Images::update`].
struct Pending;

impl ImageLoader for Pending {
    fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        Box::pin(iced::futures::future::pending())
    }
}

/// What the media proxy would send for `url`: `size` x `size` pixels (128 without a size),
/// [`FRAMES`] of them for `animated=true`, a small SVG for Twemoji.
fn served(url: &Url) -> LoadedImage {
    if url.path().ends_with(".svg") {
        return LoadedImage::Svg(Arc::from(&b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..]));
    }
    let query = |key: &str| {
        url.query_pairs()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.into_owned())
    };
    let edge = query("size")
        .and_then(|size| size.parse::<u32>().ok())
        .unwrap_or(128);
    if query("animated").as_deref() == Some("true") {
        LoadedImage::Animated(
            (0..FRAMES)
                .map(|_| Frame {
                    image: RgbaImage::new(edge, edge),
                    delay: Duration::from_millis(50),
                })
                .collect(),
        )
    } else {
        LoadedImage::Still(RgbaImage::new(edge, edge))
    }
}

/// One step: what the frame asked for, what it had to load and what it draws.
#[derive(Debug)]
struct Step {
    wanted: usize,
    loads: usize,
    /// Of those loads, URLs that had been loaded before (evicted, then asked for again).
    reloads: usize,
    /// Wanted URLs not loaded after the step's loads came in.
    missing: BTreeSet<String>,
    /// Picker cells that draw a picture.
    drawn: BTreeSet<(usize, usize)>,
    bytes: usize,
    /// Bytes of pixels the wanted URLs come to, all loaded.
    wanted_bytes: usize,
}

/// The shell's image store, driven as `App::request_images` drives it.
struct Shell {
    images: Images,
    loaded_once: HashSet<Url>,
}

impl Shell {
    fn new() -> Self {
        Self {
            images: Images::with_budget(Arc::new(Pending), DEFAULT_MAX_BYTES),
            loaded_once: HashSet::new(),
        }
    }

    fn step(&mut self, app: &App, local: &mut Local) -> Step {
        let model = main::model(app);
        let (still, animated) = media::wanted(&model, app, local);
        let new: Vec<Url> = still
            .iter()
            .chain(&animated)
            .filter(|url| self.images.state(url) == ImageState::Unknown)
            .cloned()
            .collect();
        let _ = self.images.request_all(still.iter().chain(&animated));
        let reloads = new
            .iter()
            .filter(|url| self.loaded_once.contains(*url))
            .count();
        for url in &new {
            self.images.update(Message::Loaded {
                load_id: self.images.loading_id(url).expect("load in flight"),
                url: url.clone(),
                result: Ok(Picture::from_loaded(served(url))),
            });
            self.loaded_once.insert(url.clone());
        }
        let missing = still
            .iter()
            .chain(&animated)
            .filter(|url| self.images.state(url) != ImageState::Ready)
            .map(ToString::to_string)
            .collect();
        local.media.images = self.images.clone();
        let drawn = drawn_cells(app, local);
        Step {
            wanted: still.len() + animated.len(),
            loads: new.len(),
            reloads,
            missing,
            drawn,
            bytes: self.images.bytes(),
            wanted_bytes: still
                .iter()
                .chain(&animated)
                .map(|url| served(url).byte_size())
                .sum(),
        }
    }
}

/// The picker cells in view that draw a picture, as `emoji_grid::cell_view` would: the
/// animation when it plays and is loaded, else the still.
fn drawn_cells(app: &App, local: &Local) -> BTreeSet<(usize, usize)> {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        panic!("logged in");
    };
    let state = &local.expressions;
    let images = &local.media.images;
    let model = expressions::emoji_model(app, state);
    let viewport = state.grid_viewport(app);
    let layout = emoji_grid::layout(&model, emoji_grid::columns(viewport.width));
    let top = state.emoji.scroll_y - expressions::LIST_PADDING_TOP;
    let animate = media::animate_emoji(app);
    let mut drawn = BTreeSet::new();
    for row in &layout.rows[layout.visible(top, viewport.height)] {
        let emoji_grid::GridRow::Cells {
            section,
            start,
            end,
        } = row
        else {
            continue;
        };
        for item in *start..*end {
            let emoji = emoji_grid::to_widget(&model.sections[*section].items[item].emoji);
            let ready = |url: Option<Url>| url.is_some_and(|url| images.picture(&url).is_some());
            let shows = match &emoji {
                WidgetEmoji::Unicode(_) => true,
                WidgetEmoji::Custom { .. } => {
                    (animate
                        && ready(emoji_widget::url_at(
                            &emoji,
                            endpoints,
                            emoji_grid::EMOJI_RUNG,
                            true,
                        )))
                        || ready(emoji_widget::url_at(
                            &emoji,
                            endpoints,
                            emoji_grid::EMOJI_RUNG,
                            false,
                        ))
                }
            };
            if shows {
                drawn.insert((*section, item));
            }
        }
    }
    drawn
}

/// The picker opened from a message's Add reaction button, scrolled to the community's
/// emoji.
fn open_for_reaction(app: &App, local: &mut Local) {
    local.expressions.open = Some(Open {
        channel_id: GENERAL,
        target: PickTarget::Reaction {
            channel_id: GENERAL,
            message_id: MESSAGE,
        },
        anchor: Some(Rectangle::new(
            Point::new(900.0, 200.0),
            Size::new(32.0, 32.0),
        )),
        pick_one: false,
    });
    let model = expressions::emoji_model(app, &local.expressions);
    let community = model
        .sections
        .iter()
        .position(|section| {
            section
                .items
                .iter()
                .any(|cell| matches!(&cell.emoji, flaxative_core::chat::EmojiRef::Custom { name, .. } if name == "emoji0"))
        })
        .expect("the community's section");
    let viewport = local.expressions.grid_viewport(app);
    let layout = emoji_grid::layout(&model, emoji_grid::columns(viewport.width));
    let header = layout
        .rows
        .iter()
        .position(
            |row| matches!(row, emoji_grid::GridRow::Header { section } if *section == community),
        )
        .expect("the section header");
    let _ = expressions::update(
        &mut local.expressions,
        expressions::Message::Emoji(emoji_grid::Message::Scrolled(layout.offsets[header])),
        app,
    );
}

/// Steps [`STEPS`] frames, `between` changing the view before each one (a hover, a
/// scroll, nothing), and checks that after the first loads nothing is loaded again and the
/// same cells draw every frame.
fn assert_stable(label: &str, mut between: impl FnMut(usize, &App, &mut Local)) {
    let app = app();
    let mut local = Local::default();
    open_for_reaction(&app, &mut local);
    let mut shell = Shell::new();
    let steps: Vec<Step> = (0..STEPS)
        .map(|n| {
            between(n, &app, &mut local);
            shell.step(&app, &mut local)
        })
        .collect();
    for (n, step) in steps.iter().enumerate() {
        eprintln!(
            "{label} frame {n:2}: wanted {:3}, loads {:3} (reloads {:3}), missing {:3}, cells drawn {:3}, held {:6.1} MiB of {:6.1} MiB wanted",
            step.wanted,
            step.loads,
            step.reloads,
            step.missing.len(),
            step.drawn.len(),
            step.bytes as f64 / (1024.0 * 1024.0),
            step.wanted_bytes as f64 / (1024.0 * 1024.0),
        );
    }
    let reloads: usize = steps.iter().map(|step| step.reloads).sum();
    assert_eq!(
        reloads, 0,
        "{label}: pictures already loaded were dropped and loaded again"
    );
    for (n, step) in steps.iter().enumerate() {
        assert!(
            step.missing.is_empty(),
            "{label} frame {n}: {} wanted pictures are not there: {:?}",
            step.missing.len(),
            step.missing.iter().take(5).collect::<Vec<_>>()
        );
    }
    let settled = &steps[2..];
    if label == "still" {
        assert!(
            settled.iter().all(|step| step.loads == 0),
            "{label}: a still view kept loading"
        );
    }
    if label != "scrolling" {
        // The cells in view do not change: the same ones draw every frame.
        let first = &settled[0].drawn;
        assert!(!first.is_empty(), "{label}: the picker draws its cells");
        for (n, step) in settled.iter().enumerate() {
            assert_eq!(
                &step.drawn,
                first,
                "{label} frame {}: other cells draw",
                n + 2
            );
        }
    }
    assert!(
        steps.iter().all(|step| step.bytes <= DEFAULT_MAX_BYTES),
        "{label}: the store went over its budget"
    );
}

/// A still cursor: frames come from snapshots alone (the server's presence and typing
/// events), the view does not change.
#[test]
fn a_still_reaction_picker_keeps_its_pictures() {
    assert_stable("still", |_, _, _| {});
}

/// The cursor moving over the cells: each frame hovers the next cell, which the inspector
/// shows (and plays).
#[test]
fn hovering_the_cells_keeps_the_pictures() {
    assert_stable("hovering", |n, app, local| {
        let model = expressions::emoji_model(app, &local.expressions);
        let viewport = local.expressions.grid_viewport(app);
        let layout = emoji_grid::layout(&model, emoji_grid::columns(viewport.width));
        let top = local.expressions.emoji.scroll_y - expressions::LIST_PADDING_TOP;
        let cells: Vec<(usize, usize)> = layout.rows[layout.visible(top, viewport.height)]
            .iter()
            .filter_map(|row| match row {
                emoji_grid::GridRow::Cells {
                    section,
                    start,
                    end,
                } => Some((*start..*end).map(move |item| (*section, item))),
                emoji_grid::GridRow::Header { .. } => None,
            })
            .flatten()
            .collect();
        let at = cells[n % cells.len()];
        let _ = expressions::update(
            &mut local.expressions,
            expressions::Message::Emoji(emoji_grid::Message::Hover(Some(at))),
            app,
        );
    });
}

/// Scrolling down through the community's emoji a little each frame.
#[test]
fn scrolling_the_picker_keeps_the_pictures_in_view() {
    assert_stable("scrolling", |n, app, local| {
        if n == 0 {
            return;
        }
        let y = local.expressions.emoji.scroll_y + 12.0;
        let _ = expressions::update(
            &mut local.expressions,
            expressions::Message::Emoji(emoji_grid::Message::Scrolled(y)),
            app,
        );
    });
}
