//! Member banners animate while their row is hovered (Member cosmetics plan, Task 27; spec
//! §5.9, §7): the hovered row's animation is asked for through the restricted load, plays from
//! its first frame, and gives way to the still frame when the hover ends, the window loses the
//! focus or motion is reduced; `gif_auto_play` never starts it; one animation at a time,
//! decoded at 1x when the scale factor is 1.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use flaxative_core::{App, UserAction};
use flaxative_ui::Local;
use flaxative_ui::images::{
    Frame, ImageError, ImageLoader, Images, LoadedImage, Picture, RestrictedBytes, RestrictedKind,
};
use flaxative_ui::screens::main::media::{self, Hovered};
use flaxative_ui::screens::main::{self, MainModel};
use fluxer_proto::Snowflake;
use iced::futures::future::BoxFuture;
use iced::widget::image::Handle;
use url::Url;

mod common;
use common::cosmetics::{AURORA, DUNES, MEDIA, cosmetics_app, still_1x};
use common::{ADA, CHARLIE, user};

/// A second animated banner (any id and `a_` asset: the member key carries both).
const COMET: (u64, &str) = (1_560_000_000_000_000_199, "a_99887766");

/// The banner frame delay of the animations loaded here.
const DELAY: Duration = Duration::from_millis(100);

/// ada wears the animated "Aurora", charlie the animated [`COMET`].
fn app() -> App {
    cosmetics_app(&[(ADA, AURORA), (CHARLIE, COMET)])
}

/// A plain picture of `shade`, 320x64.
fn plain(shade: u8) -> image::RgbaImage {
    image::RgbaImage::from_pixel(320, 64, image::Rgba([shade, shade, shade, 255]))
}

/// `user`'s banner, as the selectors build it.
fn banner_of(model: &MainModel, user: u64) -> flaxative_core::selectors::cosmetics::RowBanner {
    model
        .members
        .as_ref()
        .expect("the member list")
        .members()
        .find(|member| member.user_id == Snowflake(user))
        .and_then(|member| member.cosmetics.as_ref())
        .and_then(|cosmetics| cosmetics.banner.clone())
        .expect("a banner")
}

/// Loads `url` into `images` as three frames of shades 10, 20 and 30.
fn load_animation(images: &mut Images, url: &Url) {
    images.insert(
        url.clone(),
        LoadedImage::Animated(
            [10, 20, 30]
                .into_iter()
                .map(|shade| Frame {
                    image: plain(shade),
                    delay: DELAY,
                })
                .collect(),
        ),
    );
}

/// The frames of the animation at `url`, in order.
fn frames(images: &Images, url: &Url) -> Vec<Handle> {
    let Some(Picture::Animated { frames, .. }) = images.picture(url) else {
        panic!("{url} is not an animation");
    };
    frames.iter().map(|(handle, _)| handle.clone()).collect()
}

/// The pointer rests on the row it entered for [`media::BANNER_DWELL`] (UI review finding 4):
/// only then is the row's animation asked for.
fn rest(local: &mut Local) {
    local.media.elapsed += media::BANNER_DWELL;
}

/// What `user`'s row draws for its banner now.
fn drawn(app: &App, local: &Local, user: u64) -> Option<Handle> {
    let model = main::model_with(app, &local.member_list);
    let banner = banner_of(&model, user);
    local
        .media
        .member_banner(
            &banner,
            Snowflake(user),
            media::banner_scale(app, &local.media),
            media::member_banner_animates(app, &local.media, Snowflake(user)),
        )
        .cloned()
}

fn same(a: Option<&Handle>, b: Option<&Handle>) -> bool {
    a.map(Handle::id) == b.map(Handle::id)
}

/// Records every load, ordinary or restricted, and answers none.
#[derive(Default)]
struct Recorder {
    loads: Mutex<Vec<Url>>,
    restricted: Mutex<Vec<(Url, RestrictedKind)>>,
}

impl ImageLoader for Recorder {
    fn load(&self, url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        self.loads.lock().expect("loads").push(url);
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

/// Asks for what the screen wants as the shell does (`App::request_images`): the ordinary set,
/// the still banners, then the hovered row's animation.
fn request_as_the_shell(app: &App, local: &mut Local) -> Option<Url> {
    let model = main::model_with(app, &local.member_list);
    let (still, animated) = media::wanted(&model, app, local);
    let _ = local
        .media
        .images
        .request_all(still.iter().chain(&animated));
    let banners = media::banners_wanted(&model, app, local);
    let _ = media::request_banners(&mut local.media.images, &banners);
    let animation = media::banner_animation_wanted(&model, app, local);
    let _ = media::request_banner_animation(&mut local.media.images, animation.as_ref());
    animation
}

#[test]
fn hover_requests_the_animated_url_and_plays_from_frame_0() {
    let app = app();
    let recorder = Arc::new(Recorder::default());
    let mut local = Local::default();
    local.media.images = Images::new(recorder.clone());
    local.media.elapsed = Duration::from_secs(10);
    // Not hovered: no animation asked for, the still frame asked for.
    assert_eq!(request_as_the_shell(&app, &mut local), None);
    assert!(
        recorder
            .restricted
            .lock()
            .expect("restricted")
            .iter()
            .all(|(_, kind)| *kind == RestrictedKind::NameplateStill)
    );

    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    rest(&mut local);
    let animation = request_as_the_shell(&app, &mut local).expect("the hovered row's animation");
    // Aurora's animated variant, on the account's media host.
    assert!(animation.as_str().starts_with(MEDIA), "{animation}");
    assert!(
        animation
            .path()
            .ends_with(&format!("/nameplates/{}/{}.webp", AURORA.0, AURORA.1)),
        "{animation}"
    );
    assert!(
        animation
            .query_pairs()
            .any(|(key, value)| key == "animated" && value == "true"),
        "{animation}"
    );
    // Through the restricted load only, as an animation.
    assert!(
        recorder
            .restricted
            .lock()
            .expect("restricted")
            .contains(&(animation.clone(), RestrictedKind::NameplateAnimated))
    );
    assert!(
        !recorder
            .loads
            .lock()
            .expect("loads")
            .iter()
            .any(|url| url.path().contains("/nameplates/")),
        "a banner went through the ordinary load"
    );

    // Loaded a little after the hover began, it plays from the hover's start: its first frame
    // then, the second one 100 ms on.
    load_animation(&mut local.media.images, &animation);
    local
        .media
        .images
        .insert(still_1x(AURORA), LoadedImage::Still(plain(200)));
    let frames = frames(&local.media.images, &animation);
    assert!(same(drawn(&app, &local, ADA).as_ref(), Some(&frames[0])));
    local.media.elapsed =
        Duration::from_secs(10) + media::BANNER_DWELL + DELAY + Duration::from_millis(10);
    assert!(same(drawn(&app, &local, ADA).as_ref(), Some(&frames[1])));
    // A new hover starts it over.
    local.media.unhover(Hovered::MemberRow(Snowflake(ADA)));
    local.media.elapsed += Duration::from_secs(1);
    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    rest(&mut local);
    assert!(same(drawn(&app, &local, ADA).as_ref(), Some(&frames[0])));
}

#[test]
fn hover_leave_returns_to_the_still_frame() {
    let app = app();
    let mut local = Local::default();
    local.media.images = Images::new(Arc::new(Recorder::default()));
    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    rest(&mut local);
    let animation = request_as_the_shell(&app, &mut local).expect("an animation");
    load_animation(&mut local.media.images, &animation);
    local
        .media
        .images
        .insert(still_1x(AURORA), LoadedImage::Still(plain(200)));
    local.media.elapsed = DELAY * 2;
    let still = local.media.images.get(&still_1x(AURORA)).cloned();
    assert!(!same(drawn(&app, &local, ADA).as_ref(), still.as_ref()));

    local.media.unhover(Hovered::MemberRow(Snowflake(ADA)));
    assert!(same(drawn(&app, &local, ADA).as_ref(), still.as_ref()));
    // No longer wanted, and dropped from the images: nothing plays or ticks the clock.
    assert_eq!(request_as_the_shell(&app, &mut local), None);
    assert!(local.media.images.picture(&animation).is_none());
    assert!(same(drawn(&app, &local, ADA).as_ref(), still.as_ref()));
    // The pointer on the avatar alone (inside the row) still counts as the row.
    local.media.hover(Hovered::Member(Snowflake(ADA)));
    rest(&mut local);
    assert_eq!(request_as_the_shell(&app, &mut local), Some(animation));
}

#[test]
fn gif_auto_play_does_not_animate_banners() {
    let app = app();
    // "Automatically play GIFs" is on (the server's default), and the window has the focus.
    assert!(media::gif_auto_play(&app));
    let mut local = Local::default();
    let model = main::model_with(&app, &local.member_list);
    assert_eq!(media::banner_animation_wanted(&model, &app, &local), None);
    assert!(!media::member_banner_animates(
        &app,
        &local.media,
        Snowflake(ADA)
    ));
    // Loaded anyway, the animation is not drawn: the still is.
    let animation = banner_of(&model, ADA).animated_1x.expect("animated");
    load_animation(&mut local.media.images, &animation);
    local
        .media
        .images
        .insert(still_1x(AURORA), LoadedImage::Still(plain(200)));
    local.media.elapsed = DELAY;
    let still = local.media.images.get(&still_1x(AURORA)).cloned();
    assert!(same(drawn(&app, &local, ADA).as_ref(), still.as_ref()));
    // Nor does anything the ordinary set plays include a banner.
    let (still, animated) = media::wanted(&model, &app, &local);
    assert!(
        !still
            .iter()
            .chain(&animated)
            .any(|url| url.path().contains("/nameplates/"))
    );
}

#[test]
fn reduced_motion_keeps_the_still() {
    let app = app();
    // The system asks for reduced motion ("Sync with system" is on by default); this thread's
    // answer, as the shell would read it.
    media::set_system_reduced_motion(Some(true));
    assert!(media::reduced_motion(&app));
    let mut local = Local::default();
    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    rest(&mut local);
    let model = main::model_with(&app, &local.member_list);
    assert_eq!(media::banner_animation_wanted(&model, &app, &local), None);
    assert!(!media::member_banner_animates(
        &app,
        &local.media,
        Snowflake(ADA)
    ));
    let animation = banner_of(&model, ADA).animated_1x.expect("animated");
    load_animation(&mut local.media.images, &animation);
    local
        .media
        .images
        .insert(still_1x(AURORA), LoadedImage::Still(plain(200)));
    local.media.elapsed = DELAY;
    let still = local.media.images.get(&still_1x(AURORA)).cloned();
    assert!(same(drawn(&app, &local, ADA).as_ref(), still.as_ref()));
    media::set_system_reduced_motion(None);
}

#[test]
fn unfocused_window_stops_the_banner_animation() {
    let mut app = app();
    let mut local = Local::default();
    local.media.images = Images::new(Arc::new(Recorder::default()));
    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    rest(&mut local);
    let animation = request_as_the_shell(&app, &mut local).expect("an animation");
    load_animation(&mut local.media.images, &animation);
    local
        .media
        .images
        .insert(still_1x(AURORA), LoadedImage::Still(plain(200)));
    local.media.elapsed = DELAY * 2;
    let still = local.media.images.get(&still_1x(AURORA)).cloned();
    assert!(!same(drawn(&app, &local, ADA).as_ref(), still.as_ref()));

    // Mid-animation the window loses the focus: even with the row still counted as hovered
    // (the pointer has not left it), the still frame is drawn and nothing is wanted.
    user(&mut app, UserAction::WindowFocus(false));
    assert!(!media::playback_allowed(&app));
    assert!(local.media.is_row_hovered(Snowflake(ADA)));
    assert!(!media::member_banner_animates(
        &app,
        &local.media,
        Snowflake(ADA)
    ));
    assert!(same(drawn(&app, &local, ADA).as_ref(), still.as_ref()));
    assert_eq!(request_as_the_shell(&app, &mut local), None);
    assert!(local.media.images.picture(&animation).is_none());
    // Focused again, the hovered row plays again.
    user(&mut app, UserAction::WindowFocus(true));
    assert_eq!(request_as_the_shell(&app, &mut local), Some(animation));
}

#[test]
fn only_one_animation_at_a_time() {
    let app = app();
    let mut local = Local::default();
    local.media.images = Images::new(Arc::new(Recorder::default()));
    let model = main::model_with(&app, &local.member_list);
    let ada = banner_of(&model, ADA).animated_1x.expect("animated");
    let charlie = banner_of(&model, CHARLIE).animated_1x.expect("animated");

    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    rest(&mut local);
    assert_eq!(request_as_the_shell(&app, &mut local).as_ref(), Some(&ada));
    load_animation(&mut local.media.images, &ada);
    // The pointer moves to charlie's row: his entry comes before ada's exit.
    local.media.hover(Hovered::MemberRow(Snowflake(CHARLIE)));
    rest(&mut local);
    assert_eq!(
        request_as_the_shell(&app, &mut local).as_ref(),
        Some(&charlie)
    );
    assert!(
        local.media.images.picture(&ada).is_none(),
        "the first animation is dropped"
    );
    assert!(!media::member_banner_animates(
        &app,
        &local.media,
        Snowflake(ADA)
    ));
    local.media.unhover(Hovered::MemberRow(Snowflake(ADA)));
    assert_eq!(request_as_the_shell(&app, &mut local), Some(charlie));
}

#[test]
fn animation_decoded_at_1x_when_scale_is_1() {
    let app = app();
    let mut local = Local::default();
    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    rest(&mut local);
    let model = main::model_with(&app, &local.member_list);
    let size = |url: Url| {
        url.query_pairs()
            .find(|(key, _)| key == "size")
            .map(|(_, value)| value.into_owned())
    };
    // Before iced has told the monitor's scale, and at 1: the 320 px wide animation.
    for scale in [None, Some(1.0)] {
        local.media.monitor_scale = scale;
        let url = media::banner_animation_wanted(&model, &app, &local).expect("an animation");
        assert_eq!(size(url).as_deref(), Some("320"), "{scale:?}");
    }
    // Above 1, the stored width.
    local.media.monitor_scale = Some(2.0);
    let url = media::banner_animation_wanted(&model, &app, &local).expect("an animation");
    assert_eq!(size(url).as_deref(), Some("640"));
}

#[test]
fn a_still_banner_has_no_animation_to_play() {
    let app = cosmetics_app(&[(ADA, DUNES)]);
    let mut local = Local::default();
    local.media.hover(Hovered::MemberRow(Snowflake(ADA)));
    rest(&mut local);
    let model = main::model_with(&app, &local.member_list);
    assert_eq!(media::banner_animation_wanted(&model, &app, &local), None);
    local
        .media
        .images
        .insert(still_1x(DUNES), LoadedImage::Still(plain(200)));
    let still = local.media.images.get(&still_1x(DUNES)).cloned();
    assert!(same(drawn(&app, &local, ADA).as_ref(), still.as_ref()));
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

/// In the shell, a hover after the animation clock has stood still plays the banner from its
/// first frame, and the time its animation takes to load is not played through (PR #1489
/// review): the window's clock is read when the hover begins and when the animation arrives,
/// not only on a frame.
#[test]
fn hover_after_an_idle_clock_plays_from_frame_0() {
    use flaxative_ui::UiMessage;
    use flaxative_ui::app::{Services, TestDaemon};
    use flaxative_ui::shell::WindowSystem;
    use std::time::Instant;

    // A second per frame, three frames: no frame boundary is near the times read below.
    const SLOW: Duration = Duration::from_secs(1);
    let (_snapshots, snapshots) = tokio::sync::watch::channel(flaxative_ui::testing::solo(app()));
    let (events, _events) = tokio::sync::mpsc::channel(256);
    let mut services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
    services.images = Some(Arc::new(Recorder::default()));
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);

    // The last frame of the clock, then five idle minutes (and a half period) without one.
    daemon.update(UiMessage::Tick(Instant::now()));
    daemon.advance_clock(Duration::from_millis(301_500));
    daemon.update(UiMessage::Main(main::Message::Hover(Hovered::MemberRow(
        Snowflake(ADA),
    ))));
    // The pointer rests on the row: the shell's dwell timer fires (UI review finding 4).
    daemon.advance_clock(media::BANNER_DWELL);
    daemon.update(UiMessage::BannerDwell);
    let model = main::model(daemon.app());
    let animation = media::banner_animation_wanted(&model, daemon.app(), daemon.local())
        .expect("the hovered row's animation");
    // It takes 1.2 s to arrive.
    daemon.advance_clock(Duration::from_millis(1_200));
    let handles: Vec<Handle> = [10u8, 20, 30]
        .into_iter()
        .map(|shade| Handle::from_rgba(320, 64, plain(shade).into_raw()))
        .collect();
    daemon.update(UiMessage::Images(flaxative_ui::images::Message::Loaded {
        load_id: daemon.local().media.images.loading_id(&animation).expect("load in flight"),
        url: animation,
        result: Ok(Picture::Animated {
            frames: handles
                .iter()
                .map(|handle| (handle.clone(), SLOW))
                .collect(),
            period: SLOW * 3,
        }),
    }));
    // The clock starts again: the first frame drawn is the animation's first.
    daemon.update(UiMessage::Tick(Instant::now()));
    assert!(same(
        drawn(daemon.app(), daemon.local(), ADA).as_ref(),
        Some(&handles[0])
    ));
    // And it goes on from there.
    daemon.advance_clock(Duration::from_millis(1_200));
    daemon.update(UiMessage::Tick(Instant::now()));
    assert!(same(
        drawn(daemon.app(), daemon.local(), ADA).as_ref(),
        Some(&handles[1])
    ));
}

/// UI review finding 4: a wheel scroll moves rows under a still pointer, each entered in turn;
/// a row's animation is asked for only once the pointer has rested on it for
/// [`media::BANNER_DWELL`] with the list still. A fast scroll across 30 rows (every other one
/// ada's, then charlie's, both animated) asks for none; resting on the last one then asks for
/// its animation, and it plays from its first frame.
#[test]
fn a_fast_scroll_across_30_rows_requests_no_animation() {
    use flaxative_ui::screens::main::member_list::MemberViewport;
    let app = app();
    let recorder = Arc::new(Recorder::default());
    let mut local = Local::default();
    local.media.images = Images::new(recorder.clone());
    local.media.elapsed = Duration::from_secs(10);
    let rows = [ADA, CHARLIE];
    let mut previous = None;
    for step in 0..30u32 {
        // One wheel event every 16 ms, each moving the next row under the pointer.
        local.media.elapsed += Duration::from_millis(16);
        let _ = main::update(
            &mut local,
            main::Message::MemberListScrolled(MemberViewport {
                offset_y: 44.0 * step as f32,
                height: 600.0,
            }),
            &app,
        );
        let user = Snowflake(rows[step as usize % 2]);
        let _ = main::update(
            &mut local,
            main::Message::Hover(Hovered::MemberRow(user)),
            &app,
        );
        if let Some(left) = previous.replace(user) {
            let _ = main::update(
                &mut local,
                main::Message::Unhover(Hovered::MemberRow(left)),
                &app,
            );
        }
        assert_eq!(request_as_the_shell(&app, &mut local), None, "step {step}");
    }
    assert!(
        recorder
            .restricted
            .lock()
            .expect("restricted")
            .iter()
            .all(|(_, kind)| *kind != RestrictedKind::NameplateAnimated),
        "an animation was asked for while scrolling"
    );
    // The scroll stops on charlie's row (the last one entered); a little under the dwell, still
    // nothing; past it, his animation.
    local.media.elapsed += media::BANNER_DWELL - Duration::from_millis(20);
    assert_eq!(request_as_the_shell(&app, &mut local), None);
    local.media.elapsed += Duration::from_millis(20);
    let model = main::model_with(&app, &local.member_list);
    let charlie = banner_of(&model, CHARLIE).animated_1x.expect("animated");
    assert_eq!(
        request_as_the_shell(&app, &mut local),
        Some(charlie.clone())
    );
    load_animation(&mut local.media.images, &charlie);
    let frames = frames(&local.media.images, &charlie);
    assert!(same(
        drawn(&app, &local, CHARLIE).as_ref(),
        Some(&frames[0])
    ));
}
