//! The overlay runtime (Overlay plan Task 10, #1029; spec §5.4, §8.4): one thread between the
//! store and the overlay's window, driven here with the fake surface
//! (`flaxative_platform::overlay::fake`), a fake clock, a fake renderer and a fake image loader.
//! No test makes a real surface, connects to a display or draws with iced.
//!
//! Every step waits for the thread to have handled what it was sent
//! ([`OverlayRuntime::sync`]); the fake clock never moves by itself, and the thread is told
//! when it moved ([`OverlayRuntime::tick`]). The users are made up.

use std::collections::HashMap;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use flaxative::overlay_rt::{
    FrameRenderer, OverlayClock, OverlayRuntime, OverlayServices, RendererFactory, SurfaceSource,
    debug_line, visibility,
};
use flaxative_core::overlay::{
    CaptureExclusion, HiddenBecause, OverlayAvailability, OverlayBackend, OverlayCommand,
    OverlayEvent, OverlayFrame, OverlaySettings, PresenterInput, Unavailable, Verdict,
};
use flaxative_core::shell::{SessionEvent, ShellEvent};
use flaxative_core::{App, CoreConfig, CoreEvent};
use flaxative_platform::overlay::fake::{FakeOverlay, FakeOverlayControl};
use flaxative_platform::overlay::{OverlayError, OverlayOptions, OverlaySurface, SurfaceEvent};
use flaxative_ui::images::{ImageError, ImageLoader, LoadedImage};
use flaxative_ui::overlay::{Avatars, OverlayBitmap};
use fluxer_proto::status::{
    VoiceStatusChannel, VoiceStatusConnectionState, VoiceStatusParticipant, VoiceStatusPayload,
};
use futures_util::future::BoxFuture;
use image::RgbaImage;
use url::Url;

/// A clock that moves only when the test says.
#[derive(Default)]
struct FakeClock(AtomicU64);

impl OverlayClock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    fn waits(&self) -> bool {
        false
    }
}

/// What the fake renderer saw, and a switch that makes its next frame panic.
#[derive(Clone, Default)]
struct Draws {
    count: Arc<AtomicUsize>,
    panic_next: Arc<AtomicBool>,
    avatars_seen: Arc<AtomicUsize>,
}

/// Draws a bitmap 40 logical pixels wide and one device pixel high per line of the frame
/// (the rows, the notes, one more), so the tests can tell frames apart by height.
struct FakeRenderer(Draws);

impl FrameRenderer for FakeRenderer {
    fn render(
        &mut self,
        frame: &OverlayFrame,
        avatars: &Avatars,
        scale: f32,
        opaque: bool,
    ) -> OverlayBitmap {
        assert!(
            !self.0.panic_next.swap(false, Ordering::SeqCst),
            "the fake renderer was told to fail"
        );
        self.0.count.fetch_add(1, Ordering::SeqCst);
        self.0.avatars_seen.store(avatars.len(), Ordering::SeqCst);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "small positive test sizes"
        )]
        let width = (40.0 * scale).ceil() as u32;
        let lines = frame.rows.len() + frame.notes.len() + 1;
        let height = u32::try_from(lines).expect("few lines");
        let fill = if opaque { 255 } else { 0 };
        OverlayBitmap {
            width,
            height,
            scale,
            pixels: vec![fill; (width * height * 4) as usize],
        }
    }
}

/// An image loader whose loads finish when the test releases them.
#[derive(Default)]
struct GatedLoader {
    requests: Mutex<Vec<Url>>,
    gates: Mutex<HashMap<Url, tokio::sync::oneshot::Sender<()>>>,
}

impl GatedLoader {
    fn requests(&self) -> Vec<Url> {
        self.requests.lock().unwrap().clone()
    }

    fn release(&self, url: &Url) {
        let gate = self.gates.lock().unwrap().remove(url).expect("requested");
        gate.send(()).expect("load still waiting");
    }
}

impl ImageLoader for GatedLoader {
    fn load(&self, url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.requests.lock().unwrap().push(url.clone());
        self.gates.lock().unwrap().insert(url, tx);
        Box::pin(async move {
            rx.await
                .map_err(|_| ImageError("never released".to_owned()))?;
            Ok(LoadedImage::Still(RgbaImage::new(4, 4)))
        })
    }
}

/// Everything the process logs, at every level, from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("trace")
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

type Factory = Box<dyn FnMut() -> Result<Box<dyn OverlaySurface>, Unavailable> + Send>;

struct Rig {
    runtime: OverlayRuntime,
    control: FakeOverlayControl,
    clock: Arc<FakeClock>,
    reported: Arc<Mutex<Vec<CoreEvent>>>,
    /// How often the runtime asked for a surface.
    made: Arc<AtomicUsize>,
    draws: Draws,
    loader: Arc<GatedLoader>,
    _tokio: tokio::runtime::Runtime,
}

impl Rig {
    /// The fake surface: transparent, capture exclusion `Unknown`.
    fn new() -> Self {
        Self::with(|_| {})
    }

    fn with(prepare: impl FnOnce(&FakeOverlayControl)) -> Self {
        let (first, control) = FakeOverlay::new();
        prepare(&control);
        let made = Arc::new(AtomicUsize::new(0));
        let factory: Factory = {
            let control = control.clone();
            let made = Arc::clone(&made);
            let mut first = Some(first);
            Box::new(move || {
                made.fetch_add(1, Ordering::SeqCst);
                let surface = first.take().unwrap_or_else(|| control.surface());
                Ok(Box::new(surface) as Box<dyn OverlaySurface>)
            })
        };
        Self::build(SurfaceSource::Custom(factory), control, made)
    }

    fn build(surfaces: SurfaceSource, control: FakeOverlayControl, made: Arc<AtomicUsize>) -> Self {
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime");
        let clock = Arc::new(FakeClock::default());
        let reported: Arc<Mutex<Vec<CoreEvent>>> = Arc::default();
        let draws = Draws::default();
        let loader = Arc::new(GatedLoader::default());
        let renderer: RendererFactory = {
            let draws = draws.clone();
            Arc::new(move || Box::new(FakeRenderer(draws.clone())) as Box<dyn FrameRenderer>)
        };
        let runtime = OverlayRuntime::start(OverlayServices {
            surfaces,
            renderer,
            images: Some(Arc::clone(&loader) as Arc<dyn ImageLoader>),
            spawner: Some(tokio.handle().clone()),
            clock: Arc::clone(&clock) as Arc<dyn OverlayClock>,
            sink: {
                let reported = Arc::clone(&reported);
                Arc::new(move |event| reported.lock().unwrap().push(event))
            },
        });
        Self {
            runtime,
            control,
            clock,
            reported,
            made,
            draws,
            loader,
            _tokio: tokio,
        }
    }

    /// `input` at `ms`.
    fn follow(&mut self, ms: u64, input: PresenterInput) {
        self.clock.0.store(ms, Ordering::SeqCst);
        self.runtime.follow_input(input);
        self.runtime.sync();
    }

    /// The clock moves to `ms` and the thread is told.
    fn at(&self, ms: u64) {
        self.clock.0.store(ms, Ordering::SeqCst);
        self.runtime.tick();
        self.runtime.sync();
    }

    fn made(&self) -> usize {
        self.made.load(Ordering::SeqCst)
    }

    fn reported(&self) -> Vec<CoreEvent> {
        self.reported.lock().unwrap().clone()
    }

    fn availabilities(&self) -> Vec<OverlayAvailability> {
        self.reported()
            .into_iter()
            .filter_map(|event| match event {
                CoreEvent::Overlay(OverlayEvent::Availability(availability)) => Some(availability),
                _ => None,
            })
            .collect()
    }

    fn last_height(&self) -> u32 {
        self.control
            .last_bitmap()
            .expect("a frame was shown")
            .height
    }
}

fn participant(id: u64, name: &str) -> VoiceStatusParticipant {
    VoiceStatusParticipant {
        user_id: id.to_string(),
        username: name.to_lowercase(),
        display_name: name.to_owned(),
        avatar_url: None,
        is_self: id == 1,
        speaking: false,
        self_mute: false,
        self_deaf: false,
        server_mute: false,
        server_deaf: false,
        camera_on: false,
        streaming: false,
    }
}

fn people(count: u64) -> Vec<VoiceStatusParticipant> {
    const NAMES: [&str; 6] = ["Juniper", "Marlow", "Sable", "Tamsin", "Wren", "Ottoline"];
    (1..=count)
        .map(|id| participant(id, NAMES[usize::try_from(id).unwrap() % NAMES.len()]))
        .collect()
}

fn status(participants: Vec<VoiceStatusParticipant>) -> VoiceStatusPayload {
    VoiceStatusPayload {
        connection_state: VoiceStatusConnectionState::Connected,
        connected: true,
        self_user_id: Some("1".to_owned()),
        presence_status: Some("online".to_owned()),
        self_mute: false,
        self_deaf: false,
        self_video: false,
        self_stream: false,
        channel: Some(VoiceStatusChannel {
            guild_id: Some("10".to_owned()),
            guild_name: Some("Made-up guild".to_owned()),
            channel_id: "20".to_owned(),
            channel_name: Some("Hangout".to_owned()),
            participants,
        }),
        game: None,
    }
}

fn enabled() -> OverlaySettings {
    // No join and leave notes: the tests tell frames apart by their number of lines.
    OverlaySettings {
        enabled: true,
        join_leave_notes: false,
        ..OverlaySettings::default()
    }
}

fn input(participants: Vec<VoiceStatusParticipant>, verdict: Verdict) -> PresenterInput {
    PresenterInput {
        status: Some(status(participants)),
        settings: enabled(),
        verdict,
        opaque: false,
    }
}

fn shown(participants: Vec<VoiceStatusParticipant>) -> PresenterInput {
    input(participants, Verdict::Shown)
}

fn speaking(
    mut participants: Vec<VoiceStatusParticipant>,
    index: usize,
) -> Vec<VoiceStatusParticipant> {
    participants[index].speaking = true;
    participants
}

/// Waits (briefly, in real time) until `done` holds.
fn wait_until(rig: &Rig, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        std::thread::sleep(Duration::from_millis(5));
        rig.runtime.sync();
    }
}

#[test]
fn nothing_starts_while_disabled() {
    let mut rig = Rig::new();
    // Before the settings are loaded.
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example.invalid").expect("URL"),
    ));
    rig.runtime.follow(&app);
    assert!(!rig.runtime.is_started());
    // In a call with the overlay off.
    let mut off = shown(people(3));
    off.settings.enabled = false;
    off.verdict = Verdict::Hidden(HiddenBecause::Disabled);
    rig.runtime.follow_input(off.clone());
    rig.runtime.follow_input(off);
    assert!(!rig.runtime.is_started());
    assert_eq!(rig.made(), 0);
    assert_eq!(rig.control.presented(), 0);
    assert!(rig.reported().is_empty());
    // Switched on: the thread starts and makes its surface.
    rig.follow(
        0,
        input(people(3), Verdict::Hidden(HiddenBecause::NoBackend)),
    );
    assert!(rig.runtime.is_started());
    assert_eq!(rig.made(), 1);
    assert_eq!(
        rig.availabilities(),
        [OverlayAvailability::Ready {
            backend: OverlayBackend::Fake,
            experimental: false,
            exclusion: CaptureExclusion::Unknown,
        }]
    );
    // No back end yet in the store's eyes: nothing is shown.
    assert_eq!(rig.control.presented(), 0);
}

#[test]
fn one_present_per_changed_frame() {
    let mut rig = Rig::new();
    rig.follow(0, shown(people(3)));
    assert_eq!(rig.control.presented(), 1);
    assert_eq!(rig.control.mapped(), 1);
    rig.follow(200, shown(speaking(people(3), 1)));
    assert_eq!(rig.control.presented(), 2);
    // A change of the snapshot the panel does not show draws nothing.
    let mut same_frame = shown(speaking(people(3), 1));
    if let Some(status) = &mut same_frame.status {
        status.presence_status = Some("idle".to_owned());
    }
    rig.follow(400, same_frame);
    assert_eq!(rig.control.presented(), 2);
    assert_eq!(rig.draws.count.load(Ordering::SeqCst), 2);
    rig.follow(600, shown(people(4)));
    assert_eq!(rig.control.presented(), 3);
    assert_eq!(rig.last_height(), 5);
    assert_eq!(rig.control.mapped(), 1);
}

/// #1059: "Horizontal offset" and "Vertical offset" move the panel with one present, the
/// frame unchanged.
#[test]
fn offset_change_moves_the_panel() {
    let mut rig = Rig::new();
    rig.follow(0, shown(people(2)));
    assert_eq!(rig.control.presented(), 1);
    assert_eq!(rig.control.last_placement().expect("placed").offset, (0, 0));
    let mut moved = shown(people(2));
    moved.settings.offset_x = 240;
    moved.settings.offset_y = 30;
    rig.follow(200, moved.clone());
    assert_eq!(rig.control.presented(), 2);
    let placement = rig.control.last_placement().expect("placed");
    assert_eq!(placement.offset, (240, 30));
    assert_eq!(placement.margins(), (256, 46));
    // The same offset again draws nothing.
    rig.follow(400, moved);
    assert_eq!(rig.control.presented(), 2);
}

/// #1553: the window in front, as the surface says it, goes to the store once per change,
/// and is not known any more once the surface is gone.
#[test]
fn front_window_is_reported_to_the_store() {
    let mut rig = Rig::new();
    rig.follow(0, shown(people(2)));
    let fronts = |rig: &Rig| -> Vec<Option<u32>> {
        rig.reported()
            .into_iter()
            .filter_map(|event| match event {
                CoreEvent::Overlay(OverlayEvent::FrontWindow(pid)) => Some(pid),
                _ => None,
            })
            .collect()
    };
    rig.control.send(SurfaceEvent::FrontWindow(Some(4242)));
    wait_until(&rig, || fronts(&rig) == [Some(4242)]);
    // The same again says nothing.
    rig.control.send(SurfaceEvent::FrontWindow(Some(4242)));
    rig.at(200);
    assert_eq!(fronts(&rig), [Some(4242)]);
    // Leaving the call lets the surface go: the front window is not known any more.
    rig.follow(
        400,
        input(people(2), Verdict::Hidden(HiddenBecause::NotInCall)),
    );
    let mut gone = input(people(2), Verdict::Hidden(HiddenBecause::NotInCall));
    gone.status = None;
    rig.follow(600, gone);
    wait_until(&rig, || fronts(&rig) == [Some(4242), None]);
}

#[test]
fn identical_snapshots_present_once() {
    let mut rig = Rig::new();
    for ms in [0, 10, 500, 1000, 5000] {
        rig.follow(ms, shown(people(2)));
        rig.at(ms + 1);
    }
    assert_eq!(rig.control.presented(), 1);
    assert_eq!(rig.draws.count.load(Ordering::SeqCst), 1);
}

#[test]
fn changes_within_100ms_are_coalesced() {
    let mut rig = Rig::new();
    rig.follow(0, shown(people(2)));
    assert_eq!(rig.control.presented(), 1);
    rig.follow(1000, shown(people(3)));
    assert_eq!(rig.control.presented(), 2);
    rig.follow(1030, shown(people(4)));
    rig.follow(1060, shown(people(5)));
    rig.at(1099);
    assert_eq!(
        rig.control.presented(),
        2,
        "held until 100 ms after the last"
    );
    rig.at(1100);
    assert_eq!(rig.control.presented(), 3);
    assert_eq!(
        rig.last_height(),
        6,
        "the latest frame, not the ones between"
    );
    rig.at(2000);
    assert_eq!(rig.control.presented(), 3);
}

#[test]
fn speaking_change_is_presented_within_100ms() {
    let mut rig = Rig::new();
    rig.follow(0, shown(people(3)));
    // Long after the last frame: on screen at once.
    rig.follow(5000, shown(speaking(people(3), 2)));
    assert_eq!(rig.control.presented(), 2);
    // Right after a frame: on screen 100 ms after that frame, so within 100 ms of its own
    // snapshot.
    rig.follow(5040, shown(people(3)));
    assert_eq!(rig.control.presented(), 2);
    rig.at(5100);
    assert_eq!(rig.control.presented(), 3);
}

#[test]
fn hides_on_leave_lock_focus_and_toggle() {
    let mut rig = Rig::new();
    let mut ms = 0;
    for because in [
        HiddenBecause::Toggled,
        HiddenBecause::Focused,
        HiddenBecause::Locked,
        HiddenBecause::SharingScreen,
    ] {
        rig.follow(ms, shown(people(3)));
        assert_eq!(rig.control.mapped(), 1, "{because:?}");
        rig.follow(ms + 200, input(people(3), Verdict::Hidden(because)));
        assert_eq!(rig.control.mapped(), 0, "{because:?}");
        ms += 400;
    }
    assert_eq!(rig.made(), 1, "only unmapped between frames");

    // The session locks (logind, on X11): hidden at once, and the store is told.
    rig.follow(ms, shown(people(3)));
    assert_eq!(rig.control.mapped(), 1);
    rig.control.send(SurfaceEvent::Locked(true));
    rig.at(ms + 200);
    assert_eq!(rig.control.mapped(), 0);
    rig.control.send(SurfaceEvent::Locked(false));
    rig.at(ms + 400);
    assert_eq!(rig.control.mapped(), 1);
    let sessions: Vec<SessionEvent> = rig
        .reported()
        .into_iter()
        .filter_map(|event| match event {
            CoreEvent::Shell(ShellEvent::Session(event)) => Some(event),
            _ => None,
        })
        .collect();
    assert_eq!(sessions, [SessionEvent::Locked, SessionEvent::Unlocked]);
    ms += 600;

    // Leaving the call: unmapped, and the window is let go of.
    let mut left = shown(people(3));
    left.status = None;
    left.verdict = Verdict::Hidden(HiddenBecause::NotInCall);
    rig.follow(ms, left);
    assert_eq!(rig.control.mapped(), 0);
    rig.follow(ms + 200, shown(people(3)));
    assert_eq!(rig.control.mapped(), 1);
    assert_eq!(rig.made(), 2, "a new window for the next call");
}

/// The surface wakes the thread itself (#1062): a lock, a scale change or a loss is acted on
/// with nothing else happening (no snapshot, no deadline, no tick).
#[test]
fn surface_events_wake_the_thread() {
    let mut rig = Rig::new();
    rig.follow(0, shown(people(3)));
    assert_eq!(rig.control.mapped(), 1);
    // Long after the frame, so the 100 ms rule holds nothing back.
    rig.clock.0.store(1000, Ordering::SeqCst);
    rig.control.send(SurfaceEvent::Locked(true));
    wait_until(&rig, || rig.control.mapped() == 0);
    rig.control.send(SurfaceEvent::Locked(false));
    wait_until(&rig, || rig.control.mapped() == 1);
    let presented = rig.control.presented();
    rig.clock.0.store(2000, Ordering::SeqCst);
    rig.control.set_scale(2.0);
    wait_until(&rig, || rig.control.presented() == presented + 1);
    rig.control.lose();
    wait_until(&rig, || rig.made() == 2);
}

#[test]
fn screen_share_hides_when_not_excluded() {
    let mut rig = Rig::with(|control| control.set_exclusion(CaptureExclusion::NotSupported));
    rig.follow(0, shown(people(3)));
    assert_eq!(
        rig.control.capturable(),
        Some(false),
        "kept out of captures"
    );
    assert_eq!(
        rig.availabilities(),
        [OverlayAvailability::Ready {
            backend: OverlayBackend::Fake,
            experimental: false,
            exclusion: CaptureExclusion::NotSupported,
        }]
    );
    // The store's rule, fed by that availability, hides it during a screen share.
    rig.follow(
        200,
        input(people(3), Verdict::Hidden(HiddenBecause::SharingScreen)),
    );
    assert_eq!(rig.control.mapped(), 0);

    // "Show in screen captures" on: the window is not kept out.
    let mut captured = shown(people(3));
    captured.settings.in_captures = true;
    rig.follow(400, captured);
    assert_eq!(rig.control.capturable(), Some(true));
    assert_eq!(rig.control.mapped(), 1);

    // A back end that can keep it out says so.
    let mut excluded = Rig::with(|control| control.set_exclusion(CaptureExclusion::Excluded));
    excluded.follow(0, shown(people(3)));
    assert_eq!(excluded.control.capturable(), Some(false));
    assert!(matches!(
        excluded.availabilities()[..],
        [OverlayAvailability::Ready {
            exclusion: CaptureExclusion::Excluded,
            ..
        }]
    ));
}

#[test]
fn avatar_arrival_redraws_once() {
    let mut rig = Rig::new();
    let url = Url::parse("https://media.example.invalid/avatars/2/made-up.png").expect("URL");
    let mut members = people(3);
    members[1].avatar_url = Some(url.to_string());
    rig.follow(0, shown(members.clone()));
    assert_eq!(rig.control.presented(), 1, "the default avatar meanwhile");
    // The load is asked for on the async runtime.
    wait_until(&rig, || !rig.loader.requests().is_empty());
    assert_eq!(rig.loader.requests(), std::slice::from_ref(&url));
    rig.follow(300, shown(speaking(members.clone(), 1)));
    assert_eq!(rig.control.presented(), 2);
    assert_eq!(rig.loader.requests().len(), 1, "requested once");

    rig.clock.0.store(1000, Ordering::SeqCst);
    rig.loader.release(&url);
    wait_until(&rig, || rig.control.presented() == 3);
    assert_eq!(rig.draws.avatars_seen.load(Ordering::SeqCst), 1);
    rig.at(2000);
    rig.follow(2200, shown(speaking(members, 1)));
    assert_eq!(rig.control.presented(), 3, "one redraw for the arrival");
    assert_eq!(rig.loader.requests().len(), 1);
}

#[test]
fn scale_change_redraws() {
    let mut rig = Rig::new();
    rig.follow(0, shown(people(2)));
    let first = rig.control.last_bitmap().expect("shown");
    assert!((first.scale - 1.0).abs() < f32::EPSILON);
    rig.control.set_scale(2.0);
    rig.at(200);
    assert_eq!(rig.control.presented(), 2);
    let second = rig.control.last_bitmap().expect("shown");
    assert!((second.scale - 2.0).abs() < f32::EPSILON);
    assert_eq!(second.width, 80);
    rig.at(400);
    assert_eq!(rig.control.presented(), 2);

    // The compositor leaving: drawn opaque.
    rig.control.compositor_leaves();
    rig.at(600);
    assert_eq!(rig.control.presented(), 3);
    let opaque = rig.control.last_bitmap().expect("shown");
    assert!(opaque.pixels.iter().all(|byte| *byte == 255));
}

#[test]
fn lost_surface_is_recreated() {
    let mut rig = Rig::new();
    rig.follow(0, shown(people(2)));
    assert_eq!(rig.made(), 1);
    rig.control.lose();
    rig.at(200);
    assert_eq!(rig.made(), 2);
    assert_eq!(rig.control.presented(), 2);
    assert_eq!(rig.control.mapped(), 1);

    // A present that finds the window gone.
    rig.control.fail_next_present(OverlayError::Lost);
    rig.follow(400, shown(people(3)));
    assert_eq!(rig.made(), 3);
    assert_eq!(rig.control.presented(), 3);
    assert_eq!(rig.control.mapped(), 1);
    assert_eq!(rig.availabilities().len(), 1, "still the same availability");
}

#[test]
fn renderer_panic_is_contained_and_reported() {
    let mut rig = Rig::new();
    rig.follow(0, shown(people(2)));
    assert_eq!(rig.control.presented(), 1);
    rig.draws.panic_next.store(true, Ordering::SeqCst);
    rig.follow(200, shown(people(3)));
    assert_eq!(rig.control.mapped(), 0, "the window went with the fault");
    assert!(matches!(
        rig.availabilities().last(),
        Some(OverlayAvailability::Failed(_))
    ));
    // Not restarted by itself.
    rig.follow(400, shown(people(4)));
    rig.at(600);
    assert_eq!(rig.control.presented(), 1);
    assert_eq!(rig.made(), 1);
    // Switched off and on: it starts again.
    let mut off = shown(people(4));
    off.settings.enabled = false;
    off.verdict = Verdict::Hidden(HiddenBecause::Disabled);
    rig.follow(800, off);
    rig.follow(1000, shown(people(4)));
    assert_eq!(rig.made(), 2);
    assert_eq!(rig.control.presented(), 2);
    assert!(matches!(
        rig.availabilities().last(),
        Some(OverlayAvailability::Ready { .. })
    ));
}

#[test]
fn unavailable_is_reported_once() {
    let made = Arc::new(AtomicUsize::new(0));
    let factory: Factory = {
        let made = Arc::clone(&made);
        Box::new(move || {
            made.fetch_add(1, Ordering::SeqCst);
            Err(Unavailable::NoDisplay)
        })
    };
    let (_unused, control) = FakeOverlay::new();
    let mut rig = Rig::build(SurfaceSource::Custom(factory), control, Arc::clone(&made));
    rig.follow(0, shown(people(2)));
    rig.follow(200, shown(people(3)));
    rig.runtime.execute(OverlayCommand::Preview);
    rig.follow(400, shown(people(4)));
    assert_eq!(
        rig.availabilities(),
        [OverlayAvailability::Unavailable(Unavailable::NoDisplay)]
    );
    assert_eq!(rig.made(), 1);
    assert_eq!(rig.control.presented(), 0);
}

#[test]
fn no_overlay_reports_off_and_starts_nothing() {
    let (_unused, control) = FakeOverlay::new();
    let mut rig = Rig::build(
        SurfaceSource::System(OverlayOptions { no_overlay: true }),
        control,
        Arc::default(),
    );
    rig.runtime.follow_input(shown(people(2)));
    rig.runtime.execute(OverlayCommand::Preview);
    assert!(!rig.runtime.is_started());
    // `cargo xtask ci` forbids the overlay, which comes first.
    assert!(matches!(
        rig.availabilities()[..],
        [OverlayAvailability::Unavailable(
            Unavailable::Off | Unavailable::Forbidden
        )]
    ));
}

#[test]
fn preview_shows_then_hides_after_10s() {
    let mut rig = Rig::new();
    let outside = PresenterInput {
        status: None,
        settings: OverlaySettings::default(),
        verdict: Verdict::Hidden(HiddenBecause::Disabled),
        opaque: false,
    };
    rig.follow(0, outside);
    assert!(!rig.runtime.is_started());
    rig.runtime.execute(OverlayCommand::Preview);
    rig.runtime.sync();
    assert_eq!(rig.control.presented(), 1);
    assert_eq!(rig.last_height(), 6, "five sample rows");
    assert_eq!(rig.control.mapped(), 1);
    rig.at(9_999);
    assert_eq!(rig.control.mapped(), 1);
    rig.at(10_000);
    assert_eq!(rig.control.mapped(), 0);
    assert_eq!(rig.control.presented(), 1);
}

#[test]
fn shutdown_leaves_nothing_mapped() {
    let mut rig = Rig::new();
    rig.follow(0, shown(people(3)));
    assert_eq!(rig.control.mapped(), 1);
    let start = Instant::now();
    rig.runtime.shutdown();
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(rig.control.mapped(), 0);
    assert!(!rig.runtime.is_started());
    // Nothing after it starts anything again.
    rig.runtime.follow_input(shown(people(4)));
    rig.runtime.execute(OverlayCommand::Preview);
    assert!(!rig.runtime.is_started());
    assert_eq!(rig.made(), 1);
}

#[test]
fn no_names_in_the_log() {
    let logs = logs();
    let name = "Quillonette Vantablack";
    let url = Url::parse("https://media.example.invalid/avatars/7/zyzzogeton.png").expect("URL");
    let mut rig = Rig::new();
    let mut members = people(2);
    members.push(participant(7, name));
    members[2].avatar_url = Some(url.to_string());
    rig.follow(0, shown(members.clone()));
    rig.follow(200, shown(speaking(members.clone(), 2)));
    members.push(participant(8, "Zanzibarella Quorn"));
    rig.follow(400, shown(members.clone()));
    rig.clock.0.store(1000, Ordering::SeqCst);
    wait_until(&rig, || !rig.loader.requests().is_empty());
    rig.loader.release(&url);
    wait_until(&rig, || rig.draws.avatars_seen.load(Ordering::SeqCst) == 1);
    rig.draws.panic_next.store(true, Ordering::SeqCst);
    rig.follow(5000, shown(members));
    rig.runtime.shutdown();
    let text = String::from_utf8(logs.lock().unwrap().clone()).expect("UTF-8 log");
    assert!(text.contains("overlay"), "the runtime logs what it does");
    for secret in [name, "Zanzibarella", "zyzzogeton", "media.example.invalid"] {
        assert!(!text.contains(secret), "{secret} is in the log");
    }
}

/// The log's shown/hidden line says why (#705): the verdict's reason, or what the thread
/// knows besides it.
#[test]
fn visibility_says_why() {
    let shown = Verdict::Shown;
    let focused = Verdict::Hidden(HiddenBecause::Focused);
    // In a call with rows to show.
    assert_eq!(
        visibility(shown, false, false, true, true),
        (true, "in call")
    );
    // The verdict's reason.
    assert_eq!(
        visibility(focused, false, false, true, false),
        (false, "Aurora focused")
    );
    assert_eq!(
        visibility(
            Verdict::Hidden(HiddenBecause::NotInCall),
            false,
            false,
            false,
            false
        ),
        (false, "not in call")
    );
    // Shown, but nothing to draw.
    assert_eq!(
        visibility(shown, false, false, true, false),
        (false, "no rows")
    );
    // The session's lock (X11's logind) wins.
    assert_eq!(
        visibility(shown, false, true, true, true),
        (false, "locked")
    );
    // No surface while the verdict wants one.
    assert_eq!(
        visibility(shown, false, false, false, false),
        (false, "no surface")
    );
    // The preview shows whatever the verdict says.
    assert_eq!(
        visibility(focused, true, false, true, true),
        (true, "preview")
    );
}

/// `--debug-info`'s overlay line carries the stored settings, and connects to nothing (the
/// forbid switch of the gate is set, or there is no display).
#[test]
fn debug_line_names_the_settings() {
    let settings = OverlaySettings {
        enabled: true,
        ..OverlaySettings::default()
    };
    let line = debug_line(&OverlayOptions::default(), Some(&settings));
    assert!(
        line.ends_with("; on, show when unfocused, display automatic, corner top_left")
            || line.contains(
                "; on, show when unfocused, display automatic, corner top_left (automatic:"
            ),
        "{line}"
    );
    let chosen = OverlaySettings {
        output: Some("DP-3".to_owned()),
        ..settings
    };
    assert!(debug_line(&OverlayOptions::default(), Some(&chosen)).contains("display DP-3"),);
    assert!(!debug_line(&OverlayOptions::default(), None).contains("show when"));
}
