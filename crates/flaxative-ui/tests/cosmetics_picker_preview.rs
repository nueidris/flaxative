//! The cosmetics picker's preview plays the chosen banner (Charles, 2026-11-27: "in the Name
//! Style section, the preview should be animated no?"): while "Edit community profile" or
//! Settings → Profile's "Name style" card shows an animated banner, its two sample rows play
//! it, looping, from its first frame, without a hover and without the member list's dwell; a
//! click on another banner switches at once. Nothing plays under reduced motion or while the
//! window is not focused; a still banner asks for no animation; closing the picker drops the
//! animation and stops the animation clock. Still one banner animation decoded at a time: the
//! preview wins over a hovered member list row.
//!
//! Every store here is on a local instance (`127.0.0.1:4567`, its media on `127.0.0.2:4568`),
//! and no effect of these tests is carried out.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flaxative_core::{ApiResult, App, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::UiMessage;
use flaxative_ui::app::{Services, TestDaemon};
use flaxative_ui::images::{
    ImageError, ImageLoader, LoadedImage, Picture, RestrictedBytes, RestrictedKind,
};
use flaxative_ui::screens::main::cosmetics_picker::{self, Message as Pick};
use flaxative_ui::screens::main::media::{self, Hovered};
use flaxative_ui::screens::main::menus::{self, Target};
use flaxative_ui::screens::main::modals::community_profile;
use flaxative_ui::screens::settings;
use flaxative_ui::shell::{LifecycleEvent, WindowOp, WindowSystem};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{CosmeticsCatalogue, Nameplate};
use iced::futures::future::BoxFuture;
use iced::widget::image::Handle;
use iced::{Point, Size, window};
use tokio::sync::{mpsc, watch};
use url::Url;

mod common;
use common::cosmetics::{AURORA as AURORA_PLATE, DUNES as DUNES_PLATE, cosmetics_app_with};
use common::{ADA, CHARLIE, GUILD};

const CATALOGUE: &str = include_str!("../../../fixtures/cosmetics/catalogue.json");
const GUILD_NAMEPLATES: &str = include_str!("../../../fixtures/cosmetics/guild_nameplates.json");
/// "Aurora", the catalogue's animated banner.
const AURORA: Snowflake = Snowflake(AURORA_PLATE.0);
/// "Dunes", the catalogue's still banner.
const DUNES: Snowflake = Snowflake(DUNES_PLATE.0);
/// "Fireflies", Forked's animated banner.
const FIREFLIES: Snowflake = Snowflake(1_560_000_000_000_000_302);
const FIREFLIES_PLATE: (u64, &str) = (1_560_000_000_000_000_302, "a_deadbeef");
/// A second per frame, three frames: no frame boundary is near the times read below.
const SLOW: Duration = Duration::from_secs(1);

/// Records every restricted load, and answers none.
#[derive(Default)]
struct Recorder {
    restricted: Mutex<Vec<(Url, RestrictedKind)>>,
}

impl ImageLoader for Recorder {
    fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        Box::pin(async { Err(ImageError("none".to_owned())) })
    }

    fn load_restricted(
        &self,
        url: Url,
        kind: RestrictedKind,
    ) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>> {
        self.restricted
            .lock()
            .expect("restricted")
            .push((url, kind));
        Box::pin(async { Err(ImageError("none".to_owned())) })
    }
}

impl Recorder {
    /// The banner animations asked for, in order.
    fn animations(&self) -> Vec<Url> {
        self.restricted
            .lock()
            .expect("restricted")
            .iter()
            .filter(|(_, kind)| *kind == RestrictedKind::NameplateAnimated)
            .map(|(url, _)| url.clone())
            .collect()
    }
}

/// Reads no sound file.
struct NoFiles;

impl flaxative_ui::files::SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>>
    {
        Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
    }
}

/// The store with what the picker lists (the catalogue: Aurora, Dunes; Forked's banners:
/// Harbour lights, Fireflies), `wearing` as `common::cosmetics::ready` says, the window
/// focused.
fn listed(wearing: &[(u64, (u64, &str))]) -> App {
    let mut app = cosmetics_app_with(true, wearing);
    app.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(GUILD)));
    let catalogue: CosmeticsCatalogue = serde_json::from_str(CATALOGUE).expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    let nameplates: Vec<Nameplate> =
        serde_json::from_str(GUILD_NAMEPLATES).expect("guild nameplates");
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: GUILD,
        nameplates,
    }));
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    app
}

struct Booted {
    daemon: TestDaemon,
    recorder: Arc<Recorder>,
    _snapshots: watch::Sender<Arc<flaxative_core::ClientSnapshot>>,
    _events: mpsc::Receiver<flaxative_core::ClientEvent>,
}

/// The shell on `app`, its window shown, the clock's last frame then five idle minutes (and
/// a half period) without one; the system's reduced-motion setting `reduced`.
fn boot(app: App, reduced: Option<bool>) -> Booted {
    let (snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app));
    let (events, events_rx) = mpsc::channel(256);
    let recorder = Arc::new(Recorder::default());
    let mut services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
    services.images = Some(recorder.clone());
    let (_motion_tx, motion) = watch::channel(reduced);
    services.reduced_motion = Some(motion);
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
    let ops = daemon.take_ops();
    let Some(WindowOp::Open(placement)) = ops.first() else {
        panic!("the first window opens: {ops:?}");
    };
    #[expect(clippy::cast_precision_loss, reason = "small test sizes")]
    let size = Size::new(placement.size.0 as f32, placement.size.1 as f32);
    daemon.update(UiMessage::WindowLifecycle(LifecycleEvent::Window(
        window::Id::unique(),
        window::Event::Opened {
            position: None,
            size,
        },
    )));
    daemon.update(UiMessage::Tick(Instant::now()));
    daemon.advance_clock(Duration::from_millis(301_500));
    Booted {
        daemon,
        recorder,
        _snapshots: snapshots_tx,
        _events: events_rx,
    }
}

/// Opens "Edit community profile" of Forked from its menu, as a click does.
fn open_sheet(daemon: &mut TestDaemon) {
    daemon.update(UiMessage::Main(
        flaxative_ui::screens::main::Message::Menus(menus::Message::Open {
            target: Target::Guild(GUILD),
            position: Point::new(100.0, 100.0),
        }),
    ));
    let row = menus::model(daemon.app(), Target::Guild(GUILD))
        .flatten()
        .iter()
        .position(|row| {
            matches!(row, flaxative_core::menus::MenuRow::Item(item)
                if item.label == flaxative_core::menus::guild::EDIT_COMMUNITY_PROFILE)
        })
        .expect("an \"Edit community profile\" row");
    daemon.update(UiMessage::Main(
        flaxative_ui::screens::main::Message::Menus(menus::Message::Pick(row)),
    ));
    assert_eq!(
        media::picker_open(daemon.app(), daemon.local()),
        Some(Some(GUILD))
    );
}

/// A click in the sheet's picker.
fn pick_on_sheet(daemon: &mut TestDaemon, pick: Pick) {
    daemon.update(UiMessage::Main(
        flaxative_ui::screens::main::Message::CommunityProfile(community_profile::Message::Picker(
            pick,
        )),
    ));
}

/// A click in Settings → Profile's "Name style" card.
fn pick_on_card(daemon: &mut TestDaemon, pick: Pick) {
    daemon.update(UiMessage::Settings(settings::Message::Profile(
        settings::profile::Message::NameStyle(pick),
    )));
}

/// The animation of banner `id` at the size the shell decodes banners at.
fn animation_of(daemon: &TestDaemon, guild: Option<Snowflake>, id: Snowflake) -> Url {
    cosmetics_picker::sections(daemon.app(), guild)
        .into_iter()
        .flat_map(|section| section.items)
        .find(|item| item.id == Some(id))
        .and_then(|item| item.banner)
        .and_then(|banner| {
            banner
                .animated_at(media::banner_scale(daemon.app(), &daemon.local().media))
                .cloned()
        })
        .expect("an animated banner")
}

/// The still of banner `id` at the size the shell decodes banners at.
fn still_of(daemon: &TestDaemon, guild: Option<Snowflake>, id: Snowflake) -> Url {
    cosmetics_picker::sections(daemon.app(), guild)
        .into_iter()
        .flat_map(|section| section.items)
        .find(|item| item.id == Some(id))
        .and_then(|item| item.banner)
        .map(|banner| {
            banner
                .still_at(media::banner_scale(daemon.app(), &daemon.local().media))
                .clone()
        })
        .expect("a banner")
}

/// Three frames of shades `base`, `base + 10` and `base + 20`.
fn frames(base: u8) -> Vec<Handle> {
    (0..3u8)
        .map(|n| {
            let shade = base + 10 * n;
            Handle::from_rgba(
                320,
                64,
                image::RgbaImage::from_pixel(320, 64, image::Rgba([shade, shade, shade, 255]))
                    .into_raw(),
            )
        })
        .collect()
}

/// The loader answers `url` with `handles`, a [`SLOW`] second each.
fn arrives(daemon: &mut TestDaemon, url: &Url, handles: &[Handle]) {
    daemon.update(UiMessage::Images(flaxative_ui::images::Message::Loaded {
        load_id: daemon.local().media.images.loading_id(url).expect("load in flight"),
        url: url.clone(),
        result: Ok(Picture::Animated {
            frames: handles
                .iter()
                .map(|handle| (handle.clone(), SLOW))
                .collect(),
            period: SLOW * 3,
        }),
    }));
}

/// The still `url` has loaded as `handle`.
fn still_arrives(daemon: &mut TestDaemon, url: &Url, handle: &Handle) {
    daemon.update(UiMessage::Images(flaxative_ui::images::Message::Loaded {
        load_id: daemon.local().media.images.loading_id(url).expect("load in flight"),
        url: url.clone(),
        result: Ok(Picture::Still(handle.clone())),
    }));
}

/// What the sample rows of the picker of `guild` draw now.
fn drawn(daemon: &TestDaemon, guild: Option<Snowflake>) -> Option<iced::advanced::image::Id> {
    let local = daemon.local();
    let state = match guild {
        Some(_) => &local.account.community_profile.picker,
        None => &local.settings.profile.name_style,
    };
    cosmetics_picker::sample_picture(cosmetics_picker::Context {
        app: daemon.app(),
        guild,
        state,
        media: &local.media,
        fonts: None,
    })
    .map(|handle| handle.id())
}

/// The animation the shell asks for now.
fn requested(daemon: &TestDaemon) -> Option<Url> {
    let model = flaxative_ui::screens::main::model(daemon.app());
    media::banners_to_request(&model, daemon.app(), daemon.local()).1
}

/// A frame of the clock `by` from now.
fn tick_after(daemon: &mut TestDaemon, by: Duration) {
    daemon.advance_clock(by);
    daemon.update(UiMessage::Tick(Instant::now()));
}

#[test]
fn the_sheet_plays_the_worn_animated_banner_without_a_hover_from_frame_0_looping() {
    let mut booted = boot(listed(&[(CHARLIE, AURORA_PLATE)]), None);
    let daemon = &mut booted.daemon;
    assert_eq!(requested(daemon), None);
    assert!(!daemon.clock_running());
    open_sheet(daemon);
    let aurora = animation_of(daemon, Some(GUILD), AURORA);
    // Asked for at once: no hover, no dwell.
    assert_eq!(daemon.local().media.hovered, None);
    assert_eq!(requested(daemon), Some(aurora.clone()));
    assert_eq!(booted.recorder.animations(), vec![aurora.clone()]);
    // Its still meanwhile; the clock stands still while nothing animated has loaded.
    let still = frames(200).remove(0);
    still_arrives(daemon, &still_of(daemon, Some(GUILD), AURORA), &still);
    assert_eq!(drawn(daemon, Some(GUILD)), Some(still.id()));
    assert!(!daemon.clock_running());
    // It takes 1.2 s to arrive, then plays from its first frame, the clock running.
    daemon.advance_clock(Duration::from_millis(1_200));
    let handles = frames(10);
    arrives(daemon, &aurora, &handles);
    assert!(daemon.clock_running());
    daemon.update(UiMessage::Tick(Instant::now()));
    assert_eq!(drawn(daemon, Some(GUILD)), Some(handles[0].id()));
    tick_after(daemon, Duration::from_millis(1_200));
    assert_eq!(drawn(daemon, Some(GUILD)), Some(handles[1].id()));
    tick_after(daemon, Duration::from_millis(1_000));
    assert_eq!(drawn(daemon, Some(GUILD)), Some(handles[2].id()));
    // Looping: back to the first.
    tick_after(daemon, Duration::from_millis(1_000));
    assert_eq!(drawn(daemon, Some(GUILD)), Some(handles[0].id()));
    // Asked for once.
    assert_eq!(booted.recorder.animations(), vec![aurora]);
}

#[test]
fn picking_another_animated_banner_switches_the_preview_at_once() {
    let mut booted = boot(listed(&[(CHARLIE, AURORA_PLATE)]), None);
    let daemon = &mut booted.daemon;
    open_sheet(daemon);
    let aurora = animation_of(daemon, Some(GUILD), AURORA);
    arrives(daemon, &aurora, &frames(10));
    tick_after(daemon, Duration::from_millis(1_500));
    // Fireflies picked: its animation is the one asked for, Aurora's dropped; its still
    // until its animation arrives, then its first frame.
    let fireflies = animation_of(daemon, Some(GUILD), FIREFLIES);
    let still = frames(200).remove(0);
    still_arrives(daemon, &still_of(daemon, Some(GUILD), FIREFLIES), &still);
    pick_on_sheet(daemon, Pick::Banner(Some(FIREFLIES)));
    assert_eq!(requested(daemon), Some(fireflies.clone()));
    assert_eq!(
        booted.recorder.animations(),
        vec![aurora.clone(), fireflies.clone()]
    );
    assert!(!daemon.local().media.images.is_animated_banner(&aurora));
    assert_eq!(drawn(daemon, Some(GUILD)), Some(still.id()));
    daemon.advance_clock(Duration::from_millis(700));
    let handles = frames(100);
    arrives(daemon, &fireflies, &handles);
    daemon.update(UiMessage::Tick(Instant::now()));
    assert_eq!(drawn(daemon, Some(GUILD)), Some(handles[0].id()));
    tick_after(daemon, Duration::from_millis(1_200));
    assert_eq!(drawn(daemon, Some(GUILD)), Some(handles[1].id()));
}

#[test]
fn a_still_banner_asks_for_no_animation_and_the_clock_stays_still() {
    let mut booted = boot(listed(&[(CHARLIE, AURORA_PLATE)]), None);
    let daemon = &mut booted.daemon;
    open_sheet(daemon);
    let aurora = animation_of(daemon, Some(GUILD), AURORA);
    arrives(daemon, &aurora, &frames(10));
    assert!(daemon.clock_running());
    pick_on_sheet(daemon, Pick::Banner(Some(DUNES)));
    assert_eq!(requested(daemon), None);
    assert!(!daemon.local().media.images.is_animated_banner(&aurora));
    assert!(!daemon.clock_running());
    // "None" too.
    pick_on_sheet(daemon, Pick::Banner(None));
    assert_eq!(requested(daemon), None);
    assert!(!daemon.clock_running());
    assert_eq!(booted.recorder.animations(), vec![aurora]);
}

#[test]
fn closing_the_sheet_drops_the_animation_and_stops_the_clock() {
    let mut booted = boot(listed(&[(CHARLIE, AURORA_PLATE)]), None);
    let daemon = &mut booted.daemon;
    open_sheet(daemon);
    let aurora = animation_of(daemon, Some(GUILD), AURORA);
    let old_load = daemon.local().media.images.loading_id(&aurora).expect("old load");
    arrives(daemon, &aurora, &frames(10));
    assert!(daemon.clock_running());
    daemon.update(UiMessage::Main(
        flaxative_ui::screens::main::Message::CommunityProfile(community_profile::Message::Close),
    ));
    assert_eq!(media::picker_open(daemon.app(), daemon.local()), None);
    assert_eq!(requested(daemon), None);
    assert!(!daemon.local().media.images.is_animated_banner(&aurora));
    assert!(!daemon.clock_running());
    // Opened again, it plays from its first frame again once it has arrived.
    tick_after(daemon, Duration::from_millis(1_500));
    open_sheet(daemon);
    assert_eq!(requested(daemon), Some(aurora.clone()));
    let handles = frames(50);
    // A result from the previous opening must neither replace the outstanding load nor
    // restart its animation clock.
    daemon.update(UiMessage::Images(flaxative_ui::images::Message::Loaded {
        load_id: old_load,
        url: aurora.clone(),
        result: Ok(Picture::Still(frames(10).remove(0))),
    }));
    assert!(daemon.local().media.images.picture(&aurora).is_none());
    assert!(!daemon.clock_running());
    arrives(daemon, &aurora, &handles);
    daemon.update(UiMessage::Tick(Instant::now()));
    assert_eq!(drawn(daemon, Some(GUILD)), Some(handles[0].id()));
}

#[test]
fn reduced_motion_keeps_the_preview_still() {
    // The system asks for reduced motion ("Sync with system" is on by default).
    let mut booted = boot(listed(&[(CHARLIE, AURORA_PLATE)]), Some(true));
    let daemon = &mut booted.daemon;
    assert!(media::reduced_motion(daemon.app()));
    open_sheet(daemon);
    assert_eq!(requested(daemon), None);
    assert!(booted.recorder.animations().is_empty());
    let still = frames(200).remove(0);
    still_arrives(daemon, &still_of(daemon, Some(GUILD), AURORA), &still);
    assert_eq!(drawn(daemon, Some(GUILD)), Some(still.id()));
    assert!(!daemon.clock_running());
    media::set_system_reduced_motion(None);
}

#[test]
fn an_unfocused_window_keeps_the_preview_still_unless_it_stays_interactive() {
    let mut app = listed(&[(CHARLIE, AURORA_PLATE)]);
    app.apply(CoreEvent::User(UserAction::WindowFocus(false)));
    let mut booted = boot(app.clone(), None);
    let daemon = &mut booted.daemon;
    open_sheet(daemon);
    assert_eq!(requested(daemon), None);
    assert!(booted.recorder.animations().is_empty());
    let still = frames(200).remove(0);
    still_arrives(daemon, &still_of(daemon, Some(GUILD), AURORA), &still);
    assert_eq!(drawn(daemon, Some(GUILD)), Some(still.id()));
    assert!(!daemon.clock_running());
    // The window focused again: it plays.
    app.apply(CoreEvent::User(UserAction::WindowFocus(true)));
    daemon.update(UiMessage::Snapshot(flaxative_ui::testing::solo(app)));
    let aurora = animation_of(daemon, Some(GUILD), AURORA);
    assert_eq!(requested(daemon), Some(aurora.clone()));
    assert_eq!(booted.recorder.animations(), vec![aurora]);
}

#[test]
fn the_name_style_card_plays_the_picked_animated_banner_and_stops_when_it_closes() {
    let mut app = listed(&[]);
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    let mut booted = boot(app.clone(), None);
    let daemon = &mut booted.daemon;
    assert_eq!(media::picker_open(daemon.app(), daemon.local()), Some(None));
    // Nothing picked on the card: nothing plays.
    assert_eq!(requested(daemon), None);
    pick_on_card(daemon, Pick::Banner(Some(AURORA)));
    let aurora = animation_of(daemon, None, AURORA);
    assert_eq!(requested(daemon), Some(aurora.clone()));
    assert_eq!(booted.recorder.animations(), vec![aurora.clone()]);
    daemon.advance_clock(Duration::from_millis(900));
    let handles = frames(10);
    arrives(daemon, &aurora, &handles);
    assert!(daemon.clock_running());
    daemon.update(UiMessage::Tick(Instant::now()));
    assert_eq!(drawn(daemon, None), Some(handles[0].id()));
    tick_after(daemon, Duration::from_millis(1_200));
    assert_eq!(drawn(daemon, None), Some(handles[1].id()));
    // A still banner: nothing asked for, the clock stops.
    pick_on_card(daemon, Pick::Banner(Some(DUNES)));
    assert_eq!(requested(daemon), None);
    assert!(!daemon.clock_running());
    pick_on_card(daemon, Pick::Banner(Some(AURORA)));
    assert_eq!(requested(daemon), Some(aurora.clone()));
    arrives(daemon, &aurora, &handles);
    assert!(daemon.clock_running());
    // Settings closed: dropped, the clock stops.
    app.apply(CoreEvent::User(UserAction::CloseSettings));
    daemon.update(UiMessage::Snapshot(flaxative_ui::testing::solo(app)));
    assert_eq!(media::picker_open(daemon.app(), daemon.local()), None);
    assert_eq!(requested(daemon), None);
    assert!(!daemon.local().media.images.is_animated_banner(&aurora));
    assert!(!daemon.clock_running());
}

#[test]
fn the_preview_is_the_one_animation_over_a_hovered_member_list_row() {
    // ada wears the animated Fireflies in the member list; charlie the animated Aurora.
    let mut booted = boot(
        listed(&[(ADA, FIREFLIES_PLATE), (CHARLIE, AURORA_PLATE)]),
        None,
    );
    let daemon = &mut booted.daemon;
    // The pointer rests on ada's row: her banner's animation plays.
    daemon.update(UiMessage::Main(
        flaxative_ui::screens::main::Message::Hover(Hovered::MemberRow(Snowflake(ADA))),
    ));
    daemon.advance_clock(media::BANNER_DWELL);
    daemon.update(UiMessage::BannerDwell);
    let hers = requested(daemon).expect("ada's row's animation");
    assert!(daemon.local().media.images.is_animated_banner(&hers));
    // The sheet opens over the list (the row keeps its hover, its exit never comes): the
    // preview is the one animation, hers is dropped.
    open_sheet(daemon);
    let aurora = animation_of(daemon, Some(GUILD), AURORA);
    assert_ne!(aurora, hers);
    assert_eq!(requested(daemon), Some(aurora.clone()));
    assert!(daemon.local().media.images.is_animated_banner(&aurora));
    assert!(!daemon.local().media.images.is_animated_banner(&hers));
    // Closed: the row's again, the preview's dropped.
    daemon.update(UiMessage::Main(
        flaxative_ui::screens::main::Message::CommunityProfile(community_profile::Message::Close),
    ));
    assert_eq!(requested(daemon), Some(hers.clone()));
    assert!(daemon.local().media.images.is_animated_banner(&hers));
    assert!(!daemon.local().media.images.is_animated_banner(&aurora));
}
