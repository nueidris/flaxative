//! The video behind the client, from the user's CSS theme: [`WallpaperRuntime`] implements
//! `flaxative_ui::user_theme::WallpaperPlayer` with a looped, silent
//! `flaxative-media-playback` player, whose frames go to `FrameBus[VideoKey::Wallpaper]`.
//!
//! Opening and closing a player may wait for its threads, so both run on a thread of their own,
//! one after the other. While a file takes the place of another there are two players; the
//! [`Screen`] sees to it that the bus only has frames of one of them.

use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use flaxative_core::voice::SoundBytes;
use flaxative_media_playback::{MemorySource, OpenOptions, Player, PlayerEvent, VideoOut};
use flaxative_ui::user_theme::WallpaperPlayer;
use flaxative_video::{FrameBus, VideoFrame, VideoKey};
use tokio::sync::oneshot;

/// How long a file has to show its first picture. What was asked for meanwhile waits.
const FIRST_PICTURE: Duration = Duration::from_secs(10);

enum Command {
    Open {
        file: SoundBytes,
        playing: bool,
        opened: oneshot::Sender<bool>,
    },
    Play(bool),
    Close,
}

/// The player goes with it.
#[derive(Debug)]
pub struct WallpaperRuntime {
    commands: mpsc::Sender<Command>,
}

impl WallpaperRuntime {
    #[must_use]
    pub fn new(bus: FrameBus) -> Self {
        let (commands, received) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("flaxative-wallpaper".to_owned())
            .spawn(move || run(&received, bus));
        if let Err(error) = spawned {
            // Every file is then answered with "shows nothing".
            tracing::warn!(%error, "cannot start the thread of the theme's video");
        }
        Self { commands }
    }

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

impl WallpaperPlayer for WallpaperRuntime {
    fn open(
        &self,
        file: SoundBytes,
        playing: bool,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'static>> {
        let (opened, answer) = oneshot::channel();
        self.send(Command::Open {
            file,
            playing,
            opened,
        });
        // Dropped unanswered when the thread is gone.
        Box::pin(async move { answer.await.unwrap_or(false) })
    }

    fn play(&self, playing: bool) {
        self.send(Command::Play(playing));
    }

    fn close(&self) {
        self.send(Command::Close);
    }
}

/// Which player's frames go on the bus, by its number.
#[derive(Default)]
struct Turn {
    shown: Option<u64>,
    /// The one that takes over with its first frame.
    next: Option<u64>,
}

struct Screen {
    bus: FrameBus,
    turn: Mutex<Turn>,
}

impl Screen {
    fn turn(&self) -> MutexGuard<'_, Turn> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn publish(&self, player: u64, frame: VideoFrame) {
        // Held until the frame is on the bus, so that none comes after `clear`.
        let mut turn = self.turn();
        if turn.next == Some(player) {
            *turn = Turn {
                shown: Some(player),
                next: None,
            };
        }
        if turn.shown == Some(player) {
            self.bus.publish(VideoKey::Wallpaper, frame);
        }
    }

    fn expect(&self, player: u64) {
        self.turn().next = Some(player);
    }

    /// Whether the player expected last has taken over. It no longer can after this.
    fn taken_over(&self) -> bool {
        self.turn().next.take().is_none()
    }

    fn clear(&self) {
        let mut turn = self.turn();
        *turn = Turn::default();
        self.bus.remove(&VideoKey::Wallpaper);
    }
}

fn run(commands: &mpsc::Receiver<Command>, bus: FrameBus) {
    let screen = Arc::new(Screen {
        bus,
        turn: Mutex::default(),
    });
    let mut player: Option<Player> = None;
    let mut opened_so_far = 0;
    while let Ok(command) = commands.recv() {
        match command {
            Command::Play(playing) => match &player {
                Some(player) if playing => player.play(),
                Some(player) => player.pause(),
                None => {}
            },
            Command::Close => {
                screen.clear();
                player = None;
            }
            Command::Open {
                file,
                playing,
                opened,
            } => {
                opened_so_far += 1;
                screen.expect(opened_so_far);
                let (answer, answered) = mpsc::channel();
                let next = open(file, playing, opened_so_far, &screen, answer);
                let _ = answered.recv_timeout(FIRST_PICTURE);
                let shown = screen.taken_over();
                if shown {
                    player = Some(next);
                }
                let _ = opened.send(shown);
            }
        }
    }
    screen.clear();
}

/// `answer` is told when it is known whether the file shows a picture: with the first one, or
/// when there will be none.
fn open(
    file: SoundBytes,
    playing: bool,
    number: u64,
    screen: &Arc<Screen>,
    answer: mpsc::Sender<()>,
) -> Player {
    let video: VideoOut = {
        let screen = Arc::clone(screen);
        let answer = answer.clone();
        Box::new(move |frame| {
            screen.publish(number, frame);
            let _ = answer.send(());
        })
    };
    let (events, received) = mpsc::channel();
    // Ends with the player, which holds the other end.
    let listener = std::thread::Builder::new()
        .name("flaxative-wallpaper-events".to_owned())
        .spawn(move || {
            for event in received {
                if let PlayerEvent::Error(error) = event {
                    // The last picture stays when there was one.
                    tracing::warn!(%error, "the theme's video stopped");
                    let _ = answer.send(());
                }
            }
        });
    if let Err(error) = listener {
        tracing::warn!(%error, "cannot listen to the theme's video");
    }
    let options = OpenOptions {
        autoplay: playing,
        looping: true,
        ..OpenOptions::default()
    };
    let source = Arc::new(MemorySource(file.into()));
    Player::open(source, options, video, None, events)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: &[u8] = include_bytes!(
        "../../../crates/flaxative-media-playback/tests/fixtures/h264_aac_64x64.mp4"
    );

    #[tokio::test]
    async fn the_last_file_that_shows_a_picture_is_on_the_bus_until_it_is_closed() {
        let bus = FrameBus::new();
        let wallpaper = WallpaperRuntime::new(bus.clone());
        let file = |bytes: &[u8]| SoundBytes::from(bytes.to_vec());
        let shown = || bus.get(&VideoKey::Wallpaper).is_some();

        assert!(!wallpaper.open(file(b"not a video"), true).await);
        assert!(!shown());
        assert!(wallpaper.open(file(VIDEO), false).await);
        assert!(shown());
        assert!(!wallpaper.open(file(b"not a video"), true).await);
        assert!(shown());
        assert!(wallpaper.open(file(VIDEO), true).await);

        wallpaper.close();
        // Answered after the close, by the same thread.
        assert!(!wallpaper.open(file(b"not a video"), true).await);
        assert!(!shown());
    }

    #[test]
    fn only_one_player_has_the_screen() {
        let screen = Screen {
            bus: FrameBus::new(),
            turn: Mutex::default(),
        };
        let publish = |player| {
            let frame = VideoFrame::i420(2, 2, 0, vec![0; 4], vec![128], vec![128]);
            let before = screen.bus.generation(&VideoKey::Wallpaper);
            screen.publish(player, frame);
            screen.bus.generation(&VideoKey::Wallpaper) != before
        };
        screen.expect(1);
        assert!(publish(1) && publish(1));
        assert!(screen.taken_over());

        // The second gives up before it has shown anything.
        screen.expect(2);
        assert!(publish(1));
        assert!(!screen.taken_over());
        assert!(!publish(2) && publish(1));

        screen.expect(3);
        assert!(publish(3) && !publish(1));
        assert!(screen.taken_over());
        screen.clear();
        assert!(!publish(3) && !publish(1));
        assert_eq!(screen.bus.keys(), []);
    }
}
