//! The theme's video on real players: it loops, pauses, is replaced while the store has all its
//! players open, and leaves no thread behind.
//!
//! Its own binary: the limit of open players and `wait_for_players` count the whole process.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use flaxative::wallpaper_rt::WallpaperRuntime;
use flaxative_core::voice::SoundBytes;
use flaxative_media_playback::{
    HwPreference, MAX_PLAYERS, MemorySource, OpenOptions, Player, wait_for_players,
};
use flaxative_ui::user_theme::{NotShown, WallpaperPlayer};
use flaxative_video::{FrameBus, VideoKey};

/// About a second long, with sound.
const VIDEO: &[u8] =
    include_bytes!("../../../crates/flaxative-media-playback/tests/fixtures/h264_aac_64x64.mp4");
const LONG: Duration = Duration::from_secs(30);

fn file(bytes: &[u8]) -> SoundBytes {
    SoundBytes::from(bytes.to_vec())
}

fn generation(bus: &FrameBus) -> Option<u64> {
    bus.generation(&VideoKey::Wallpaper)
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < LONG, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A paused player that shows its first frame.
fn other_player() -> Player {
    let (shown, first_frame) = mpsc::channel();
    let (events, _) = mpsc::channel();
    let player = Player::open(
        Arc::new(MemorySource(VIDEO.into())),
        OpenOptions {
            hardware: HwPreference::Off,
            ..OpenOptions::default()
        },
        Box::new(move |_| {
            let _ = shown.send(());
        }),
        None,
        events,
    );
    first_frame.recv_timeout(LONG).expect("a first frame");
    player
}

#[tokio::test]
async fn it_loops_pauses_is_replaced_and_ends() {
    let bus = FrameBus::new();
    let wallpaper = WallpaperRuntime::new(bus.clone());
    assert_eq!(wallpaper.open(file(VIDEO), true).await, Ok(()));

    std::thread::sleep(Duration::from_secs(3));
    let after_the_clip = generation(&bus);
    wait_for("it goes on past the end of the clip", || {
        generation(&bus) != after_the_clip
    });

    wallpaper.play(false);
    std::thread::sleep(Duration::from_millis(500));
    let paused = generation(&bus);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(generation(&bus), paused, "no frame while paused");
    assert!(paused.is_some(), "the last frame stays");
    wallpaper.play(true);
    wait_for("it goes on after the pause", || generation(&bus) != paused);

    // All the store opens, beside the one on screen and the one that takes its place.
    let others: Vec<Player> = (0..MAX_PLAYERS - 2).map(|_| other_player()).collect();
    let replaced: Vec<_> = (0..4).map(|_| wallpaper.open(file(VIDEO), true)).collect();
    for shown in replaced {
        let shown = shown.await;
        assert_eq!(shown, Ok(()), "each file takes the place of the one before");
    }
    let broken = wallpaper.open(file(b"not a video"), true);
    assert_eq!(broken.await, Err(NotShown::NoPicture));
    let kept = generation(&bus);
    wait_for("the last good file plays on", || generation(&bus) != kept);
    drop(others);

    // Quit with a file just asked for.
    let unanswered = wallpaper.open(file(VIDEO), true);
    drop(wallpaper);
    let _ = unanswered.await;
    wait_for("the bus is cleared", || bus.keys().is_empty());
    assert!(wait_for_players(LONG), "no player thread is left");
    assert_eq!(bus.keys(), []);
}
