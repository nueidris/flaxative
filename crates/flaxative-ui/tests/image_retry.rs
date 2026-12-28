//! Failed images are retried as the web app's `ImageCacheUtils.ts` does (Daily use spec §3.10,
//! #209): two retries a cycle at `min(d + 2·d·random, 10 s)` from d = 1 s, then a cooldown of
//! `min(60 s, 2 s · 2^(cycle − 1))`; window focus wakes the failed ones at most once per 15 s;
//! the fallback shows meanwhile. Time and randomness are injected, so nothing here sleeps.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flaxative_ui::images::{
    FOCUS_WAKE_INTERVAL, ImageError, ImageLoader, ImageState, Images, LoadedImage, Message,
    Picture, failure_cooldown,
};
use iced::futures::future::BoxFuture;
use iced::widget::image::Handle;
use url::Url;

#[derive(Default)]
struct CountingLoader(AtomicUsize);

impl CountingLoader {
    fn loads(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

impl ImageLoader for CountingLoader {
    fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Box::pin(async { Err(ImageError("never polled".to_owned())) })
    }
}

/// A clock the test moves by hand.
#[derive(Clone)]
struct Clock(Arc<Mutex<Instant>>);

impl Clock {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }
    fn now(&self) -> Instant {
        *self.0.lock().expect("clock")
    }
    fn advance(&self, by: Duration) {
        *self.0.lock().expect("clock") += by;
    }
    fn set(&self, at: Instant) {
        *self.0.lock().expect("clock") = at;
    }
}

struct Fixture {
    images: Images,
    loader: Arc<CountingLoader>,
    clock: Clock,
    url: Url,
}

/// `random` is what `Math.random()` returns, every time.
fn fixture(random: f64) -> Fixture {
    let loader = Arc::new(CountingLoader::default());
    let clock = Clock::new();
    let tick = clock.clone();
    let images = Images::new(loader.clone())
        .with_clock(move || tick.now())
        .with_random(move || random);
    Fixture {
        images,
        loader,
        clock,
        url: Url::parse("https://media.example/avatars/1/abc.webp?size=80").expect("url"),
    }
}

impl Fixture {
    fn request(&mut self) {
        let _ = self.images.request(&self.url);
    }
    fn fail(&mut self, error: &str) {
        self.images.update(Message::Loaded {
            load_id: self.images.loading_id(&self.url).expect("load in flight"),
            url: self.url.clone(),
            result: Err(ImageError(error.to_owned())),
        });
    }
    fn succeed(&mut self) {
        self.images.update(Message::Loaded {
            load_id: self.images.loading_id(&self.url).expect("load in flight"),
            url: self.url.clone(),
            result: Ok(Picture::Still(Handle::from_rgba(1, 1, vec![0, 0, 0, 255]))),
        });
    }
    fn state(&self) -> ImageState {
        self.images.state(&self.url)
    }
    fn failed(&self) -> (u32, u32, Duration) {
        match self.state() {
            ImageState::Failed {
                attempts,
                cycle,
                retry_at,
            } => (
                attempts,
                cycle,
                retry_at.saturating_duration_since(self.clock.now()),
            ),
            other => panic!("expected a failure, got {other:?}"),
        }
    }
    /// Fails the load in flight, then requests the image again once its retry is due.
    fn fail_and_wait(&mut self) -> (u32, u32, Duration) {
        self.fail("connection reset");
        let failed = self.failed();
        self.clock.advance(failed.2);
        failed
    }
}

const fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

#[test]
fn retry_schedule_matches_original() {
    // random = 0.5: d grows 1 → 1 + 2·1·0.5 = 2 → 2 + 2·2·0.5 = 4 (ImageCacheUtils.ts:177-181).
    let mut f = fixture(0.5);
    f.request();
    assert_eq!(f.loader.loads(), 1);
    assert_eq!(f.fail_and_wait(), (1, 0, secs(2)));
    f.request();
    assert_eq!(f.loader.loads(), 2);
    assert_eq!(f.fail_and_wait(), (2, 0, secs(4)));
    f.request();
    assert_eq!(f.loader.loads(), 3);
    // The third failure ends the cycle: cooldown 2 s, the delay starts again from 1 s.
    assert_eq!(f.fail_and_wait(), (0, 1, secs(2)));
    f.request();
    assert_eq!(f.loader.loads(), 4);
    assert_eq!(f.fail_and_wait(), (1, 1, secs(2)));

    // The delay never exceeds 10 s: random = 1 triples it, 1 → 3 → 9, then 27 is capped.
    let mut f = fixture(1.0);
    f.request();
    assert_eq!(f.fail_and_wait(), (1, 0, secs(3)));
    f.request();
    assert_eq!(f.fail_and_wait(), (2, 0, secs(9)));
    f.request();
    assert_eq!(f.fail_and_wait(), (0, 1, secs(2)));
    f.request();
    assert_eq!(f.fail_and_wait(), (1, 1, secs(3)));
    f.request();
    assert_eq!(f.fail_and_wait(), (2, 1, secs(9)));

    // random = 0: the delay stays at 1 s.
    let mut f = fixture(0.0);
    f.request();
    assert_eq!(f.fail_and_wait(), (1, 0, secs(1)));
    f.request();
    assert_eq!(f.fail_and_wait(), (2, 0, secs(1)));
}

#[test]
fn delay_is_capped_at_ten_seconds() {
    let loader = Arc::new(CountingLoader::default());
    let clock = Clock::new();
    let tick = clock.clone();
    // 1 → 1 + 2·1·4 = 9 → 9 + 2·9·4 = 81, capped to 10.
    let mut images = Images::new(loader)
        .with_clock(move || tick.now())
        .with_random(|| 4.0);
    let url = Url::parse("https://media.example/a.png").expect("url");
    let _ = images.request(&url);
    images.update(Message::Loaded {
        load_id: images.loading_id(&url).expect("load in flight"),
        url: url.clone(),
        result: Err(ImageError("x".to_owned())),
    });
    clock.advance(secs(9));
    let _ = images.request(&url);
    images.update(Message::Loaded {
        load_id: images.loading_id(&url).expect("load in flight"),
        url: url.clone(),
        result: Err(ImageError("x".to_owned())),
    });
    let ImageState::Failed { retry_at, .. } = images.state(&url) else {
        panic!("failed");
    };
    assert_eq!(retry_at - clock.now(), secs(10));
}

#[test]
fn cooldown_doubles_to_60s() {
    assert_eq!(failure_cooldown(0), secs(2));
    let expected = [2, 4, 8, 16, 32, 60, 60, 60];
    for (cycle, want) in (1u32..).zip(expected) {
        assert_eq!(failure_cooldown(cycle), secs(want), "cycle {cycle}");
    }
    assert_eq!(failure_cooldown(u32::MAX), secs(60));

    // Through the store: every third failure in a row ends a cycle.
    let mut f = fixture(0.0);
    for (cycle, want) in (1u32..).zip(expected) {
        f.request();
        f.fail_and_wait();
        f.request();
        f.fail_and_wait();
        f.request();
        assert_eq!(f.fail_and_wait(), (0, cycle, secs(want)));
    }
}

#[test]
fn request_while_cooling_down_does_not_refetch() {
    let mut f = fixture(0.5);
    f.request();
    f.fail("timed out");
    // Shown again and again before the retry is due: nothing is fetched.
    for _ in 0..5 {
        f.clock.advance(Duration::from_millis(300));
        f.request();
    }
    assert_eq!(f.loader.loads(), 1);
    assert_eq!(
        f.images.next_retry(),
        Some(f.clock.now() + Duration::from_millis(500))
    );
    f.clock.advance(Duration::from_millis(500));
    f.request();
    assert_eq!(f.loader.loads(), 2);
    assert_eq!(f.state(), ImageState::Loading);
    // Loading: asking again does not start a second load.
    f.request();
    assert_eq!(f.loader.loads(), 2);
    assert_eq!(f.images.next_retry(), None);

    // In a cooldown between cycles, likewise.
    f.fail("x");
    f.clock.advance(secs(4));
    f.request();
    f.fail("x");
    assert_eq!(f.failed(), (0, 1, secs(2)));
    f.clock.advance(Duration::from_millis(1999));
    f.request();
    assert_eq!(f.loader.loads(), 3);
    f.clock.advance(Duration::from_millis(1));
    f.request();
    assert_eq!(f.loader.loads(), 4);
}

#[test]
fn not_found_is_retried_like_any_failure() {
    // The original loads through an `<img>` and never sees a status, so a 404 is a failure
    // like any other.
    let mut f = fixture(0.5);
    f.request();
    f.fail("HTTP 404 Not Found");
    assert_eq!(f.failed(), (1, 0, secs(2)));
    f.clock.advance(secs(2));
    f.request();
    assert_eq!(f.loader.loads(), 2);
    f.fail("HTTP 404 Not Found");
    assert_eq!(f.failed(), (2, 0, secs(4)));
}

#[test]
fn success_replaces_fallback() {
    let mut f = fixture(0.5);
    f.request();
    f.fail("x");
    // Meanwhile there is no picture: views show the fallback (initials, default avatar).
    assert!(f.images.get(&f.url).is_none());
    assert!(f.images.picture(&f.url).is_none());
    f.clock.advance(secs(2));
    f.request();
    f.succeed();
    assert_eq!(f.state(), ImageState::Ready);
    assert!(f.images.get(&f.url).is_some());
    assert_eq!(f.images.next_retry(), None);
    // Loaded: never fetched again while kept.
    f.clock.advance(secs(3600));
    f.request();
    assert_eq!(f.loader.loads(), 2);

    // Success resets the schedule: a later failure starts from the first retry.
    f.images.forget(&f.url);
    f.request();
    f.fail("x");
    assert_eq!(f.failed(), (1, 0, secs(2)));
}

#[test]
fn focus_wakes_due_retries_throttled_15s() {
    let mut f = fixture(0.5);
    let start = f.clock.now();
    f.request();
    f.fail("x");
    // Focus wakes the failed image at once (`wakeRecoveriesOnAttention`): its retry is due.
    assert!(f.images.wake_on_focus());
    assert_eq!(f.failed().2, Duration::ZERO);
    f.request();
    assert_eq!(f.loader.loads(), 2);
    f.fail("x");
    assert_eq!(f.failed(), (2, 0, secs(4)));

    // Focus again within 15 s of the last wake: nothing, the retry waits for its time.
    f.clock.advance(secs(3));
    assert!(!f.images.wake_on_focus());
    f.request();
    assert_eq!(f.loader.loads(), 2);
    f.clock.advance(secs(1));
    f.request();
    assert_eq!(f.loader.loads(), 3);
    f.clock
        .set(start + FOCUS_WAKE_INTERVAL - Duration::from_millis(1));
    assert!(!f.images.wake_on_focus());

    // A cooldown between cycles is woken too.
    f.fail("x");
    assert_eq!(f.failed(), (0, 1, secs(2)));
    f.clock.set(start + FOCUS_WAKE_INTERVAL);
    assert!(f.images.wake_on_focus());
    f.request();
    assert_eq!(f.loader.loads(), 4);
    // A load in flight is left alone.
    assert!(!f.images.wake_on_focus());
    f.clock.advance(FOCUS_WAKE_INTERVAL);
    assert!(f.images.wake_on_focus());
    assert_eq!(f.state(), ImageState::Loading);
    assert_eq!(f.loader.loads(), 4);
}

#[test]
fn forgetting_resets_the_schedule() {
    let mut f = fixture(0.5);
    f.request();
    f.fail("x");
    f.images.forget(&f.url);
    assert_eq!(f.state(), ImageState::Unknown);
    f.request();
    assert_eq!(f.loader.loads(), 2);
    f.fail("x");
    assert_eq!(f.failed(), (1, 0, secs(2)));
}
