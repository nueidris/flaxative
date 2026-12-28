//! The video behind the client, from the user's CSS theme: [`WallpaperRuntime`] implements
//! `flaxative_ui::user_theme::WallpaperPlayer` with a looped, silent
//! `flaxative-media-playback` player, whose frames go to `FrameBus[VideoKey::Wallpaper]`.
//!
//! One thread, the [`Control`], takes every command in the order given and waits for none of them:
//! a player tells it when it shows its first picture, and one no longer needed is stopped on a
//! second thread, since `Player`'s `Drop` waits for the player's threads. While a file takes the
//! place of another there are two players; the [`Screen`] sees to it that the bus only has frames
//! of one of them.

use std::collections::{BTreeMap, VecDeque};
use std::pin::Pin;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use flaxative_core::voice::SoundBytes;
use flaxative_media_playback::{MemorySource, OpenOptions, Player, PlayerEvent, VideoOut};
use flaxative_ui::user_theme::{NotShown, WallpaperPlayer};
use flaxative_video::{FrameBus, VideoFrame, VideoKey};
use tokio::sync::oneshot;

/// How long a file has to show its first picture. The files asked for meanwhile wait.
const FIRST_PICTURE: Duration = Duration::from_secs(10);
/// How many files wait for their turn, beside the one being opened.
const MAX_WAITING: usize = 4;
/// The players there are at once, those still stopping included: what
/// `flaxative_media_playback::MAX_PLAYERS` has beyond the store's.
const MAX_OWN_PLAYERS: usize = 2;

enum Command {
    Open {
        number: u64,
        playing: bool,
    },
    Play(bool),
    Close,
    /// It is known whether this player shows a picture.
    Settled(u64),
    /// A player has stopped.
    Retired,
}

/// Told once it is known whether a file shows a picture.
type Shown = oneshot::Sender<Result<(), NotShown>>;

/// The players go with it.
pub struct WallpaperRuntime {
    screen: Arc<Screen>,
    /// The only strong one: the control thread ends when it is gone.
    commands: Arc<mpsc::Sender<Command>>,
}

impl WallpaperRuntime {
    #[must_use]
    pub fn new(bus: FrameBus) -> Self {
        let (wallpaper, received) = Self::unattended(bus);
        let (retired, stopping) = mpsc::channel();
        let control = Control::<Player>::new(&wallpaper, retired);
        let commands = Arc::downgrade(&wallpaper.commands);
        let spawned = std::thread::Builder::new()
            .name("flaxative-wallpaper-stop".to_owned())
            .spawn(move || stop_players(&stopping, &commands))
            .and_then(|_| {
                std::thread::Builder::new()
                    .name("flaxative-wallpaper".to_owned())
                    .spawn(move || control.run(received))
            });
        if let Err(error) = spawned {
            // Every file is then refused.
            tracing::warn!(%error, "cannot start the threads of the theme's video");
        }
        wallpaper
    }

    fn unattended(bus: FrameBus) -> (Self, mpsc::Receiver<Command>) {
        let (commands, received) = mpsc::channel();
        let wallpaper = Self {
            screen: Arc::new(Screen {
                bus,
                turn: Mutex::default(),
            }),
            commands: Arc::new(commands),
        };
        (wallpaper, received)
    }

    /// Asks for `file` after those asked for before, or refuses it at once. No answer comes when
    /// the thread ends.
    fn ask(
        &self,
        file: SoundBytes,
        playing: bool,
    ) -> Result<oneshot::Receiver<Result<(), NotShown>>, NotShown> {
        let (shown, answer) = oneshot::channel();
        let mut turn = self.screen.turn();
        if turn.waiting.len() >= MAX_WAITING {
            return Err(NotShown::Busy);
        }
        let number = turn.asked + 1;
        // Sent under the lock, so that the thread finds the request.
        self.commands
            .send(Command::Open { number, playing })
            .map_err(|_| NotShown::Closed)?;
        turn.asked = number;
        turn.waiting.insert(number, Request { file, shown });
        Ok(answer)
    }
}

impl std::fmt::Debug for WallpaperRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WallpaperRuntime").finish_non_exhaustive()
    }
}

impl Drop for WallpaperRuntime {
    fn drop(&mut self) {
        self.screen.clear(self.screen.turn());
    }
}

impl WallpaperPlayer for WallpaperRuntime {
    fn open(
        &self,
        file: SoundBytes,
        playing: bool,
    ) -> Pin<Box<dyn Future<Output = Result<(), NotShown>> + Send + 'static>> {
        let answer = self.ask(file, playing);
        if let Err(why) = &answer {
            tracing::debug!(?why, "the theme's video is refused");
        }
        Box::pin(async move { answer?.await.unwrap_or(Err(NotShown::Closed)) })
    }

    fn play(&self, playing: bool) {
        let _ = self.commands.send(Command::Play(playing));
    }

    /// The bus is clear and the files that waited are answered when this returns.
    fn close(&self) {
        let turn = self.screen.turn();
        // Sent under the lock: a file asked for later comes after it.
        let _ = self.commands.send(Command::Close);
        self.screen.clear(turn);
    }
}

struct Request {
    file: SoundBytes,
    shown: Shown,
}

/// Which player's frames go on the bus, by its number, and the files without a player yet.
#[derive(Default)]
struct Turn {
    shown: Option<u64>,
    /// The one that takes over with its first frame.
    next: Option<u64>,
    waiting: BTreeMap<u64, Request>,
    /// The number given last.
    asked: u64,
}

struct Screen {
    bus: FrameBus,
    turn: Mutex<Turn>,
}

impl Screen {
    fn turn(&self) -> MutexGuard<'_, Turn> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `player` has taken over with this frame.
    fn publish(&self, player: u64, frame: VideoFrame) -> bool {
        // Held until the frame is on the bus, so that none comes after `clear`.
        let mut turn = self.turn();
        let takes_over = turn.next == Some(player);
        if takes_over {
            turn.shown = turn.next.take();
        }
        if turn.shown == Some(player) {
            self.bus.publish(VideoKey::Wallpaper, frame);
        }
        takes_over
    }

    /// The file `number`, whose player takes over next, unless it was closed meanwhile.
    fn start(&self, number: u64) -> Option<Request> {
        let mut turn = self.turn();
        let request = turn.waiting.remove(&number)?;
        turn.next = Some(number);
        Some(request)
    }

    /// Whether `player` has the screen. It can no longer take over after this.
    fn settle(&self, player: u64) -> Result<(), NotShown> {
        let mut turn = self.turn();
        if turn.next == Some(player) {
            turn.next = None;
            return Err(NotShown::NoPicture);
        }
        if turn.shown == Some(player) {
            Ok(())
        } else {
            Err(NotShown::Closed)
        }
    }

    /// Takes the screen from every player and gives up the files that wait.
    fn clear(&self, mut turn: MutexGuard<'_, Turn>) {
        turn.shown = None;
        turn.next = None;
        let cancelled = std::mem::take(&mut turn.waiting);
        self.bus.remove(&VideoKey::Wallpaper);
        drop(turn);
        for request in cancelled.into_values() {
            let _ = request.shown.send(Err(NotShown::Closed));
        }
    }
}

/// What a player's threads hold. It keeps neither the screen nor the control thread alive.
#[derive(Clone)]
struct Cue {
    number: u64,
    screen: Weak<Screen>,
    commands: Weak<mpsc::Sender<Command>>,
}

impl Cue {
    fn show(&self, frame: VideoFrame) {
        let screen = self.screen.upgrade();
        if screen.is_some_and(|screen| screen.publish(self.number, frame)) {
            self.settled();
        }
    }

    fn settled(&self) {
        if let Some(commands) = self.commands.upgrade() {
            let _ = commands.send(Command::Settled(self.number));
        }
    }
}

/// A player, as far as the [`Control`] knows it. Dropping it may take a while.
trait Film: Send + 'static {
    /// Returns at once; `cue` is told of every frame, and when there will be none.
    fn start(file: SoundBytes, playing: bool, cue: Cue) -> Self;
    fn set_playing(&self, playing: bool);
}

struct Opening<P> {
    number: u64,
    player: P,
    deadline: Instant,
    shown: Shown,
}

struct Control<P: Film> {
    screen: Arc<Screen>,
    commands: Weak<mpsc::Sender<Command>>,
    /// The files that wait, in the order asked for, and whether each is to play.
    queue: VecDeque<(u64, bool)>,
    opening: Option<Opening<P>>,
    player: Option<P>,
    /// To the thread that stops players.
    retired: mpsc::Sender<P>,
    /// How many of them have not stopped yet.
    retiring: usize,
}

impl<P: Film> Control<P> {
    fn new(wallpaper: &WallpaperRuntime, retired: mpsc::Sender<P>) -> Self {
        Self {
            screen: Arc::clone(&wallpaper.screen),
            commands: Arc::downgrade(&wallpaper.commands),
            queue: VecDeque::new(),
            opening: None,
            player: None,
            retired,
            retiring: 0,
        }
    }

    /// `commands` is dropped before `self`, whose `Drop` then answers all that was accepted.
    fn run(mut self, commands: mpsc::Receiver<Command>) {
        loop {
            let command = match &self.opening {
                None => commands.recv().map_err(RecvTimeoutError::from),
                Some(opening) => {
                    let left = opening.deadline.saturating_duration_since(Instant::now());
                    commands.recv_timeout(left)
                }
            };
            match command {
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.expire(Instant::now());
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Open { number, playing } => self.queue.push_back((number, playing)),
            Command::Play(playing) => {
                for (_, plays) in &mut self.queue {
                    *plays = playing;
                }
                let opening = self.opening.as_ref().map(|opening| &opening.player);
                for player in self.player.iter().chain(opening) {
                    player.set_playing(playing);
                }
            }
            Command::Close => {
                self.queue.clear();
                if let Some(opening) = self.opening.take() {
                    self.retire(opening.player);
                    let _ = opening.shown.send(Err(NotShown::Closed));
                }
                if let Some(player) = self.player.take() {
                    self.retire(player);
                }
            }
            Command::Settled(number) => {
                if self.opening.as_ref().is_some_and(|o| o.number == number) {
                    self.settle();
                }
            }
            Command::Retired => self.retiring = self.retiring.saturating_sub(1),
        }
        self.open_next();
    }

    /// Gives up the file being opened when its time is over at `now`.
    fn expire(&mut self, now: Instant) {
        if self.opening.as_ref().is_some_and(|o| o.deadline <= now) {
            self.settle();
            self.open_next();
        }
    }

    fn settle(&mut self) {
        let Some(opening) = self.opening.take() else {
            return;
        };
        let shown = self.screen.settle(opening.number);
        let unused = if shown.is_ok() {
            self.player.replace(opening.player)
        } else {
            Some(opening.player)
        };
        if let Some(player) = unused {
            self.retire(player);
        }
        let _ = opening.shown.send(shown);
    }

    fn open_next(&mut self) {
        while self.opening.is_none()
            && usize::from(self.player.is_some()) + self.retiring < MAX_OWN_PLAYERS
        {
            let Some((number, playing)) = self.queue.pop_front() else {
                return;
            };
            let Some(Request { file, shown }) = self.screen.start(number) else {
                continue;
            };
            let cue = Cue {
                number,
                screen: Arc::downgrade(&self.screen),
                commands: Weak::clone(&self.commands),
            };
            self.opening = Some(Opening {
                number,
                player: P::start(file, playing, cue),
                deadline: Instant::now() + FIRST_PICTURE,
                shown,
            });
        }
    }

    fn retire(&mut self, player: P) {
        // It may wait for another one to stop first.
        player.set_playing(false);
        if self.retired.send(player).is_ok() {
            self.retiring += 1;
        }
    }
}

impl<P: Film> Drop for Control<P> {
    fn drop(&mut self) {
        self.screen.clear(self.screen.turn());
        // One on each thread: the process waits only so long for them when it quits.
        if let Some(player) = self.player.take() {
            self.retire(player);
        }
        if let Some(opening) = self.opening.take() {
            let _ = opening.shown.send(Err(NotShown::Closed));
            drop(opening.player);
        }
    }
}

/// Stops one player after the other, until the control thread is gone.
fn stop_players<P>(stopping: &mpsc::Receiver<P>, commands: &Weak<mpsc::Sender<Command>>) {
    for player in stopping {
        drop(player);
        if let Some(commands) = commands.upgrade() {
            let _ = commands.send(Command::Retired);
        }
    }
}

impl Film for Player {
    fn start(file: SoundBytes, playing: bool, cue: Cue) -> Self {
        let video: VideoOut = {
            let cue = cue.clone();
            Box::new(move |frame| cue.show(frame))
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
                        cue.settled();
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

    fn set_playing(&self, playing: bool) {
        if playing {
            self.play();
        } else {
            self.pause();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use futures_util::FutureExt as _;
    use tokio::sync::oneshot::error::TryRecvError;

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

        let no_picture = Err(NotShown::NoPicture);

        let broken = wallpaper.open(file(b"not a video"), true);
        assert_eq!(broken.await, no_picture);
        assert!(!shown());
        assert_eq!(wallpaper.open(file(VIDEO), false).await, Ok(()));
        assert!(shown());
        let broken = wallpaper.open(file(b"not a video"), true);
        assert_eq!(broken.await, no_picture);
        assert!(shown());
        assert_eq!(wallpaper.open(file(VIDEO), true).await, Ok(()));

        wallpaper.close();
        // Answered after the close, by the same thread.
        let broken = wallpaper.open(file(b"not a video"), true);
        assert_eq!(broken.await, no_picture);
        assert!(!shown());
    }

    #[test]
    fn only_one_player_has_the_screen() {
        let screen = Screen {
            bus: FrameBus::new(),
            turn: Mutex::default(),
        };
        let publish = |player| {
            let before = screen.bus.generation(&VideoKey::Wallpaper);
            screen.publish(player, frame(0));
            screen.bus.generation(&VideoKey::Wallpaper) != before
        };
        let expect = |player| screen.turn().next = Some(player);
        expect(1);
        assert!(publish(1) && publish(1));
        assert_eq!(screen.settle(1), Ok(()));

        // The second gives up before it has shown anything.
        expect(2);
        assert!(publish(1));
        assert_eq!(screen.settle(2), Err(NotShown::NoPicture));
        assert!(!publish(2) && publish(1));

        expect(3);
        assert!(publish(3) && !publish(1));
        assert_eq!(screen.settle(3), Ok(()));
        screen.clear(screen.turn());
        assert_eq!(screen.settle(3), Err(NotShown::Closed));
        assert!(!publish(3) && !publish(1));
        assert_eq!(screen.bus.keys(), []);
    }

    struct Fake {
        file: SoundBytes,
        playing: Cell<bool>,
        cue: Cue,
    }

    impl Film for Fake {
        fn start(file: SoundBytes, playing: bool, cue: Cue) -> Self {
            Self {
                file,
                playing: Cell::new(playing),
                cue,
            }
        }

        fn set_playing(&self, playing: bool) {
            self.playing.set(playing);
        }
    }

    type Answer = oneshot::Receiver<Result<(), NotShown>>;

    /// The control thread's work done by hand, with players that do what the test says. They
    /// stop only in [`Rig::stop_one`].
    struct Rig {
        wallpaper: WallpaperRuntime,
        control: Control<Fake>,
        commands: mpsc::Receiver<Command>,
        stopping: mpsc::Receiver<Fake>,
        bus: FrameBus,
    }

    fn frame(luma: u8) -> VideoFrame {
        VideoFrame::i420(2, 2, 0, vec![luma; 4], vec![128], vec![128])
    }

    fn named(name: u8) -> SoundBytes {
        vec![name].into()
    }

    impl Rig {
        fn new() -> Self {
            let bus = FrameBus::new();
            let (wallpaper, commands) = WallpaperRuntime::unattended(bus.clone());
            let (retired, stopping) = mpsc::channel();
            Self {
                control: Control::new(&wallpaper, retired),
                wallpaper,
                commands,
                stopping,
                bus,
            }
        }

        /// With the file `name` on the screen, playing.
        fn showing(name: u8) -> Self {
            let mut rig = Self::new();
            let mut answer = rig.open(name);
            rig.show_next(name);
            assert_eq!(answer.try_recv(), Ok(Ok(())));
            rig
        }

        fn work(&mut self) {
            while let Ok(command) = self.commands.try_recv() {
                self.control.handle(command);
            }
        }

        fn open(&mut self, name: u8) -> Answer {
            let answer = self.wallpaper.ask(named(name), true).unwrap();
            self.work();
            answer
        }

        fn shown(&self) -> &Fake {
            self.control.player.as_ref().expect("a player on screen")
        }

        fn opening(&self) -> &Fake {
            &self.control.opening.as_ref().expect("a file opening").player
        }

        /// The file being opened shows its first picture.
        fn show_next(&mut self, luma: u8) {
            self.opening().cue.show(frame(luma));
            self.work();
        }

        fn stop_one(&mut self) -> u8 {
            let player = self.stopping.try_recv().expect("a player to stop");
            let name = player.file.as_slice()[0];
            drop(player);
            self.control.handle(Command::Retired);
            name
        }

        fn on_screen(&self) -> Option<VideoFrame> {
            self.bus.get(&VideoKey::Wallpaper).map(|(_, frame)| frame)
        }
    }

    #[test]
    fn the_video_before_plays_until_the_next_shows_a_picture() {
        let mut rig = Rig::showing(1);
        let mut second = rig.open(2);
        rig.shown().cue.show(frame(10));
        assert_eq!(rig.on_screen(), Some(frame(10)));
        assert_eq!(second.try_recv(), Err(TryRecvError::Empty));

        // The control thread has not heard of it yet.
        rig.opening().cue.show(frame(20));
        rig.shown().cue.show(frame(11));
        assert_eq!(rig.on_screen(), Some(frame(20)));
        rig.work();
        assert_eq!(second.try_recv(), Ok(Ok(())));
        assert_eq!(rig.shown().file, named(2));
        assert_eq!(rig.stop_one(), 1);
    }

    #[test]
    fn a_pause_reaches_every_video_asked_for_before_it() {
        let mut rig = Rig::showing(1);
        let mut second = rig.open(2);
        let _third = rig.open(3);
        rig.wallpaper.play(false);
        rig.work();
        assert!(!rig.shown().playing.get() && !rig.opening().playing.get());

        // It shows its picture while paused.
        rig.show_next(20);
        assert_eq!(second.try_recv(), Ok(Ok(())));
        assert!(!rig.shown().playing.get());
        rig.stop_one();
        assert_eq!(rig.opening().file, named(3));
        assert!(!rig.opening().playing.get());

        rig.wallpaper.play(true);
        rig.work();
        assert!(rig.shown().playing.get() && rig.opening().playing.get());
    }

    #[test]
    fn closing_takes_effect_before_the_thread_hears_of_it() {
        let mut rig = Rig::showing(1);
        let mut second = rig.open(2);
        let mut third = rig.open(3);
        // Its first picture is on the way to the control thread when all is closed.
        rig.opening().cue.show(frame(20));
        rig.wallpaper.close();
        assert_eq!(rig.on_screen(), None);
        assert_eq!(third.try_recv(), Ok(Err(NotShown::Closed)));
        rig.shown().cue.show(frame(11));
        rig.opening().cue.show(frame(21));
        assert_eq!(rig.on_screen(), None);

        // Asked for after the close, which must not take it along.
        let mut fourth = rig.open(4);
        assert_eq!(second.try_recv(), Ok(Err(NotShown::Closed)));
        assert!(rig.control.player.is_none() && rig.control.opening.is_none());
        assert_eq!(rig.stop_one(), 2);
        assert_eq!(rig.opening().file, named(4));
        assert_eq!(rig.stop_one(), 1);
        rig.show_next(40);
        assert_eq!(fourth.try_recv(), Ok(Ok(())));
        assert_eq!(rig.on_screen(), Some(frame(40)));
    }

    #[test]
    fn a_stopping_player_holds_back_the_next_file_and_nothing_else() {
        let mut rig = Rig::showing(1);
        let _second = rig.open(2);
        rig.show_next(20);
        let mut third = rig.open(3);
        assert!(rig.control.opening.is_none(), "two players are left");
        rig.wallpaper.play(false);
        rig.work();
        assert!(!rig.shown().playing.get());
        rig.wallpaper.close();
        rig.work();
        assert_eq!(third.try_recv(), Ok(Err(NotShown::Closed)));
        assert_eq!(rig.on_screen(), None);

        let _fourth = rig.open(4);
        assert!(rig.control.opening.is_none(), "both are still stopping");
        assert_eq!(rig.stop_one(), 1);
        assert_eq!(rig.opening().file, named(4));
    }

    #[test]
    fn a_file_without_a_picture_leaves_the_video_before() {
        let mut rig = Rig::showing(1);
        let mut broken = rig.open(2);
        rig.opening().cue.settled();
        rig.work();
        assert_eq!(broken.try_recv(), Ok(Err(NotShown::NoPicture)));
        assert_eq!(rig.stop_one(), 2);

        let mut slow = rig.open(3);
        let late = rig.opening().cue.clone();
        rig.control.expire(Instant::now());
        assert_eq!(slow.try_recv(), Err(TryRecvError::Empty));
        rig.control.expire(Instant::now() + FIRST_PICTURE);
        assert_eq!(slow.try_recv(), Ok(Err(NotShown::NoPicture)));
        late.show(frame(30));
        late.settled();
        rig.work();
        assert_eq!(rig.on_screen(), Some(frame(1)));
        assert_eq!(rig.shown().file, named(1));
        assert_eq!(rig.stop_one(), 3);
    }

    #[test]
    fn files_are_tried_in_order_and_refused_when_too_many_wait() {
        let mut rig = Rig::showing(1);
        let names = [2, 3, 4, 5, 6];
        assert_eq!(names.len(), MAX_WAITING + 1);
        let answers = names.map(|name| rig.open(name));
        let refused = rig.wallpaper.open(named(7), true);
        assert_eq!(refused.now_or_never(), Some(Err(NotShown::Busy)));
        assert_eq!(rig.on_screen(), Some(frame(1)));

        for (name, mut answer) in names.into_iter().zip(answers) {
            assert_eq!(rig.opening().file, named(name));
            assert_eq!(answer.try_recv(), Err(TryRecvError::Empty));
            rig.show_next(name);
            assert_eq!(answer.try_recv(), Ok(Ok(())));
            assert_eq!(rig.on_screen(), Some(frame(name)));
            rig.stop_one();
        }
        assert!(rig.control.opening.is_none());

        drop(rig.commands);
        let refused = rig.wallpaper.open(named(8), true);
        assert_eq!(refused.now_or_never(), Some(Err(NotShown::Closed)));
    }

    #[test]
    fn players_do_not_keep_the_control_thread() {
        let mut rig = Rig::showing(1);
        let mut second = rig.open(2);
        let mut third = rig.open(3);
        let cues = [rig.shown().cue.clone(), rig.opening().cue.clone()];

        drop(rig.wallpaper);
        assert_eq!(third.try_recv(), Ok(Err(NotShown::Closed)));
        assert!(matches!(
            rig.commands.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        drop(rig.control);
        assert_eq!(second.try_recv(), Ok(Err(NotShown::Closed)));
        for cue in cues {
            cue.show(frame(9));
            cue.settled();
        }
        assert_eq!(rig.bus.keys(), []);
        assert_eq!(rig.stopping.try_recv().unwrap().file, named(1));
    }
}
