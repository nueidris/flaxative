//! Entity images on the main screen: what is loaded, what is hovered, the animation clock,
//! and which images the screen wants right now.
//!
//! When an animated image (an `a_` hash) plays is the web app's rule, per surface
//! (`fork:fluxer_app/src/features/app/hooks/useShouldAnimate.ts:45-49`: avatars and guild
//! icons have no setting and play "on interaction"):
//!
//! - guild rail icon: while its rail item is hovered (`UseGuildListItemInteraction.tsx:66-85`);
//! - message author: while the message row is hovered (`MessageAvatar.tsx:74`,
//!   `forceAnimate={isHovering}`);
//! - member list: while its row or the avatar itself is hovered (the row is the hover target
//!   member cosmetics need, spec §5.9; the avatar is inside it, so the avatar plays as before
//!   and also while the pointer is elsewhere on the row);
//! - DM list, user area: while the avatar itself is hovered (`Avatar.tsx:124`);
//! - voice participants and call tiles: while the participant speaks
//!   (`AvatarWithPresence.tsx:53-80`, `VoiceParticipantTile.tsx:308`; the original also
//!   requires reduced motion to be off: [`speaking_animates`]);
//! - profile popout: the 80 px avatar always (`ProfileCardBanner.tsx:141-151`,
//!   `forceAnimate forceAnimateIgnoringSettings`); the banner like the guild banner, but
//!   hovered on the popout's banner (`ProfileCardBanner.tsx:61-69`, `kind: 'gif'`);
//! - a reaction's animated custom emoji: always while "Play animated emoji"
//!   (`animate_emoji`) is on, else while its pill is hovered or its tooltip is open
//!   (`MessageReactions.tsx:142`, `useEmojiURL({isHovering: isHovering || tooltipHovering})`,
//!   `useShouldAnimate({kind: 'emoji'})`);
//! - guild banner: always while "Automatically play GIFs" (`gif_auto_play`, synced, default
//!   on) is on, else while hovered (`useGuildBannerPresentation.ts:152-160`, `kind: 'gif'`).
//! - a soundboard sound's animated custom emoji (#1525): in the popout's grid, the tiles in
//!   view while "Play animated emoji" (`animate_emoji`) is on, the emoji picker grid's rule
//!   (`expressions::emoji_grid::wanted_animated`); a sound shown as playing (its tile, the
//!   emoji after the member's name in the voice sidebar and over their call tile) for as
//!   long as its effect shows, unless motion is reduced ([`sound_playing_animates`]).
//!
//! The original's data saver (`useShouldAnimate.ts:62-76`, `useSaveData`: the browser's
//! `navigator.connection.saveData`) stops every animation; a desktop Chromium never sets it
//! (it is the mobile browsers' Lite mode), so the Electron app always animates as above, and
//! so does this client (#213). Entity pictures are asked for at the window's density, the
//! monitor's factor times the zoom ([`banner_scale`], `Images::set_density`,
//! `images::at_density`), as the web app asks at its `devicePixelRatio`: 320 px avatars and
//! icons on a 2x display (#213).
//!
//! Hover ends when the window loses the focus (`useHover.ts:56-75`), so nothing plays
//! behind another window except someone speaking, unless "Stay fully interactive when
//! unfocused" is on.
//!
//! Emoji, GIFs and stickers read one selector, [`motion`] (Settings spec §10.2): the
//! account's "Play animated emojis", "Automatically play GIFs" and "Sticker animations"
//! under the reduced-motion table of `flaxative_core::settings::accessibility::motion`, with the
//! system's reduced-motion setting as the shell last read it ([`system_reduced_motion`]).
//! None of them plays while the window is not active ([`playback_allowed`],
//! `getAnimatedMediaPlaybackAllowed`): focused, or "Stay fully interactive when unfocused".

use std::time::Duration;

use flaxative_core::selectors::cosmetics::{RowBanner, RowFont};
use flaxative_core::{App, Avatar, MediaImage};
use flaxative_video::FrameBus;
use fluxer_proto::Snowflake;
use iced::widget::image::Handle;
use url::Url;

use super::model::MainModel;
use crate::cosmetic_fonts::FONT_LOADS_IN_FLIGHT;
use crate::images::Images;
use crate::widgets::avatar;
use crate::widgets::game_icon::{GameIconSize, GameIconSlot};

/// What the pointer is over, as far as animation is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hovered {
    /// A guild's rail item.
    Guild(Snowflake),
    /// The guild banner at the top of the sidebar.
    Banner,
    /// A message row, by message id.
    Message(Snowflake),
    /// A member list avatar, by user id.
    Member(Snowflake),
    /// A member list row, by user id (member cosmetics spec §5.9): kept apart from
    /// [`State::hovered`], since the row's avatar ([`Hovered::Member`]) is inside it and
    /// stays hovered with it ([`State::is_row_hovered`]).
    MemberRow(Snowflake),
    /// A card of the member list's Activity section, by user id (game icons spec §7.8): it is
    /// highlighted while hovered. Nothing animates.
    ActivityCard(Snowflake),
    /// A DM list avatar, by channel id.
    Dm(Snowflake),
    /// A DM's entry in the guild rail, by channel id (#783).
    RailDm(Snowflake),
    /// The user area's avatar.
    UserArea,
    /// The banner of the open profile popout.
    ProfileBanner,
    /// A voice channel's row in the sidebar, by channel id: it hides its user-limit badge
    /// (Daily use 36). Nothing animates.
    VoiceChannel(Snowflake),
    /// A banner's picture in community settings' Banners tab, by banner id (member cosmetics
    /// plan Task 31): an animated banner plays while it is hovered.
    Nameplate(Snowflake),
    /// The picture of the cosmetics picker's "Your banner" card (personal name banners client
    /// plan Task 8): an animated banner plays while it is hovered.
    PersonalBanner,
}

/// Whether entering or leaving this target can change the window's wanted image set.
/// Purely visual hover effects (highlighted activity cards, voice-row badges) need only the
/// normal widget redraw; they don't need a full screen model and image demand pass.
#[must_use]
pub fn hover_changes_wanted(target: Hovered) -> bool {
    matches!(
        target,
        Hovered::Guild(_)
            | Hovered::Banner
            | Hovered::Message(_)
            | Hovered::Member(_)
            | Hovered::MemberRow(_)
            | Hovered::Dm(_)
            | Hovered::RailDm(_)
            | Hovered::UserArea
            | Hovered::ProfileBanner
            | Hovered::Nameplate(_)
            | Hovered::PersonalBanner
    )
}

/// Whether a hover transition changes media demand, including the animation that the old
/// target may stop when a new target takes its place.
#[must_use]
pub fn hover_transition_changes_wanted(previous: Option<Hovered>, target: Hovered) -> bool {
    hover_changes_wanted(target) || previous.is_some_and(hover_changes_wanted)
}

/// Local pointer motion still runs the normal update and draw. Only skip the
/// window-wide scans when neither the requested media nor camera set can change.
pub(crate) fn requires_scan(previous: Option<Hovered>, event: &super::Message) -> bool {
    use super::{Message, media_viewer, messages, threads};
    use crate::widgets::{rich_text, text_selection};

    match event {
        Message::Hover(target) | Message::Unhover(target) => {
            hover_transition_changes_wanted(previous, *target)
        }
        Message::MediaViewer(media_viewer::Message::DragTo(_)) => false,
        Message::Messages(chat)
        | Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(chat))) => {
            !matches!(
                chat,
                messages::Message::RichText {
                    event: rich_text::Message::Select(text_selection::Event::Drag(_)),
                    ..
                }
            )
        }
        _ => true,
    }
}

/// How long the pointer rests on a member list row, the list still, before its banner's
/// animation is asked for (UI review finding 4): a wheel scroll moves rows under a still
/// pointer, and each row passed would otherwise start a download and a decode.
pub const BANNER_DWELL: Duration = Duration::from_millis(200);

/// The view-local image state (in `Local::media`).
#[derive(Clone, Debug, Default)]
pub struct State {
    pub images: Images,
    pub hovered: Option<Hovered>,
    guild_corners: Vec<GuildCorner>,
    /// The window's animation clock: time since the shell started.
    pub elapsed: Duration,
    /// [`State::elapsed`] when the hover began, so a hovered animation starts at its first
    /// frame as an `<img>` whose source just changed does.
    hover_since: Duration,
    /// The animated URLs wanted now; the shell ticks the clock while one of them is loaded.
    pub playing: Vec<Url>,
    /// The reaction pill under the pointer (or whose tooltip is open). Kept apart from
    /// [`State::hovered`]: the pill is inside its message's row, which stays hovered.
    reaction: Option<ReactionHover>,
    /// The member list row under the pointer, and the clock when the hover began. Kept apart
    /// from [`State::hovered`] as [`State::reaction`] is: the row's avatar is inside it.
    row: Option<(Snowflake, Duration)>,
    /// The banner animation that last arrived, and the clock then ([`State::banner_arrived`]).
    banner_arrived: Option<(Url, Duration)>,
    /// The animation the open cosmetics picker's sample rows play, and the clock when they
    /// began to ([`State::follow_preview`]); `None` while they play nothing.
    preview: Option<(Url, Duration)>,
    /// The clock when the member list last scrolled ([`State::member_list_scrolled`]): a
    /// row's banner waits [`BANNER_DWELL`] from then too.
    scrolled_at: Option<Duration>,
    /// The clock when the hovered member list row's banner animation is due
    /// ([`banner_dwell_due`]), for the shell's timer; `None` when none waits.
    pub dwell_due: Option<Duration>,
    /// The lightbox's zoom, pan and rotation (Text chat 22).
    pub viewer: super::media_viewer::State,
    /// The video frames the runtime publishes (screen shares, their previews, the local
    /// capture), read by `widgets::video` when it draws. A new one is empty until the
    /// runtime hands its bus over.
    pub frames: FrameBus,
    /// The video players' view state: the pointer, drags, the controls' idle clock, the
    /// keyboard's player and the GIFVs told to the store (Text chat 67).
    pub videos: crate::widgets::video_player::Players,
    /// The audio cards' view state: the card under the pointer, drags of their bars and
    /// volume sliders (Daily use 37a).
    pub audio: crate::widgets::message_content::audio::Local,
    /// The pictures of the image files in the composers' upload trays (#782).
    pub previews: super::composer::attachments::Previews,
    /// The soundboard's animations asked for and not dropped since
    /// ([`State::retain_soundboard_animations`]).
    soundboard_animations: std::collections::HashSet<Url>,
    /// Local rail expansion belongs to the account, even for a background group.
    pub(crate) expanded_folders: std::collections::HashSet<(flaxative_core::AccountKey, i64)>,
    /// The scale factor of the window's monitor, as iced last reported it (`Rescaled`, and
    /// asked when the window opens); `None` before (taken as 1). With the zoom it decides the
    /// size banners are decoded at ([`banner_scale`]).
    pub monitor_scale: Option<f32>,
    /// The window's height in the UI's logical pixels, as iced last reported it (opened,
    /// resized); `None` before. The guild banner is at most 30 % of it (#208).
    pub window_height: Option<f32>,
    /// The window's width in the UI's logical pixels, for the responsive Friends sidebar.
    pub window_width: Option<f32>,
    /// The flag banners' rasters (flag banners, #1528): those of the member list's rows near
    /// its viewport and the picker's samples, made on each request pass ([`prepare_flags`]),
    /// at most `flag_banner::raster::MAX_TEXTURES`.
    pub flags: crate::widgets::flag_banner::Cache,
    /// A flag waves on screen ([`flag_waving`]): the shell ticks the animation clock while it
    /// does, and only then.
    pub flag_waving: bool,
    /// When the picker's samples began to wave their flag, and which one.
    flag_preview: Option<Duration>,
    flag_preview_code: Option<fluxer_proto::models::FlagCode>,
}

/// A hovered reaction pill: its message, its custom emoji, and the clock when the hover
/// began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReactionHover {
    message: Snowflake,
    emoji: Snowflake,
    since: Duration,
}

/// GuildsLayout.module.css transitions border-radius over 70ms ease-out.
#[derive(Clone, Copy, Debug)]
struct GuildCorner {
    id: Snowflake,
    start: Duration,
    from: f32,
    to: f32,
}

impl GuildCorner {
    fn progress(self, now: Duration) -> f32 {
        (now.saturating_sub(self.start).as_secs_f32() / 0.070).min(1.0)
    }

    fn value(self, now: Duration) -> f32 {
        let t = flaxative_core::theme_css::Easing::EaseOut.at(self.progress(now));
        self.from + (self.to - self.from) * t
    }
}

impl State {
    pub(crate) fn transition_guild(&mut self, previous: Option<Hovered>, reduced: bool) {
        if reduced {
            self.guild_corners.clear();
            return;
        }
        let now = self.elapsed;
        self.guild_corners
            .retain(|corner| corner.progress(now) < 1.0);
        for (target, to) in [(previous, 0.0), (self.hovered, 1.0)] {
            if let Some(Hovered::Guild(id)) = target {
                let from = self.guild_corner(id, previous == target);
                self.guild_corners.retain(|corner| corner.id != id);
                self.guild_corners.push(GuildCorner {
                    id,
                    start: now,
                    from,
                    to,
                });
            }
        }
    }

    pub(crate) fn guild_corner(&self, id: Snowflake, hovered: bool) -> f32 {
        self.guild_corners
            .iter()
            .find(|corner| corner.id == id && corner.progress(self.elapsed) < 1.0)
            .map_or(if hovered { 1.0 } else { 0.0 }, |corner| {
                corner.value(self.elapsed)
            })
    }

    pub(crate) fn guild_animating(&self) -> bool {
        self.guild_corners
            .iter()
            .any(|corner| corner.progress(self.elapsed) < 1.0)
    }

    /// The pointer entered the pill of custom emoji `emoji` under `message` (or its tooltip
    /// opened).
    pub fn hover_reaction(&mut self, message: Snowflake, emoji: Snowflake) {
        if self
            .reaction
            .is_none_or(|hover| (hover.message, hover.emoji) != (message, emoji))
        {
            self.reaction = Some(ReactionHover {
                message,
                emoji,
                since: self.elapsed,
            });
        }
    }

    /// The pointer left that pill and its tooltip.
    pub fn unhover_reaction(&mut self, message: Snowflake, emoji: Snowflake) {
        if self
            .reaction
            .is_some_and(|hover| (hover.message, hover.emoji) == (message, emoji))
        {
            self.reaction = None;
        }
    }

    /// The custom emoji whose pill is hovered under `message`, with the time since the
    /// hover began (a hovered animation starts at its first frame).
    #[must_use]
    pub fn hovered_reaction(&self, message: Snowflake) -> Option<(Snowflake, Duration)> {
        self.reaction
            .filter(|hover| hover.message == message)
            .map(|hover| (hover.emoji, self.elapsed.saturating_sub(hover.since)))
    }

    /// Nothing is hovered (the window lost the focus, `useHover.ts:56-75`).
    pub fn unhover_all(&mut self) {
        self.guild_corners.clear();
        self.hovered = None;
        self.reaction = None;
        self.row = None;
    }

    /// The pointer entered `target`.
    pub fn hover(&mut self, target: Hovered) {
        if let Hovered::MemberRow(user) = target {
            if self.row.is_none_or(|(hovered, _)| hovered != user) {
                self.row = Some((user, self.elapsed));
            }
            return;
        }
        if self.hovered != Some(target) {
            self.hovered = Some(target);
            self.hover_since = self.elapsed;
        }
    }

    /// The pointer left `target` (an exit that arrives after the next entry changes nothing).
    pub fn unhover(&mut self, target: Hovered) {
        if let Hovered::MemberRow(user) = target {
            if self.row.is_some_and(|(hovered, _)| hovered == user) {
                self.row = None;
            }
            return;
        }
        if self.hovered == Some(target) {
            self.hovered = None;
        }
    }

    /// Whether `target` is hovered.
    #[must_use]
    pub fn is_hovered(&self, target: Hovered) -> bool {
        match target {
            Hovered::MemberRow(user) => self.row.is_some_and(|(hovered, _)| hovered == user),
            target => self.hovered == Some(target),
        }
    }

    /// Whether `user`'s member list row is hovered: the row itself, or its avatar (which is
    /// inside it).
    #[must_use]
    pub fn is_row_hovered(&self, user: Snowflake) -> bool {
        self.is_hovered(Hovered::MemberRow(user)) || self.is_hovered(Hovered::Member(user))
    }

    /// What the avatar of `user`'s member list row draws: animated while the row is hovered
    /// ([`State::is_row_hovered`]), from the first frame when the row's hover began (the
    /// pointer reaching the avatar inside it does not start it over).
    #[must_use]
    pub fn member_avatar(&self, avatar: &Avatar, user: Snowflake) -> avatar::Source {
        let since = self.row_since(user);
        avatar::source(
            &self.images,
            avatar,
            since.is_some(),
            since.map_or(self.elapsed, |since| self.elapsed.saturating_sub(since)),
        )
    }

    /// The member list scrolled: the row under the pointer waits [`BANNER_DWELL`] from now
    /// before its banner animates.
    pub fn member_list_scrolled(&mut self) {
        self.scrolled_at = Some(self.elapsed);
    }

    /// When the banner of `user`'s hovered member list row may animate: [`BANNER_DWELL`]
    /// after its hover began or the list last scrolled, whichever is later; `None` while
    /// the row is not hovered.
    fn row_dwell_end(&self, user: Snowflake) -> Option<Duration> {
        let since = self.row_since(user)?;
        Some(since.max(self.scrolled_at.unwrap_or_default()) + BANNER_DWELL)
    }

    /// Whether the pointer has rested on `user`'s member list row for [`BANNER_DWELL`] with
    /// the list still ([`State::row_dwell_end`]).
    #[must_use]
    pub fn row_dwelt(&self, user: Snowflake) -> bool {
        self.row_dwell_end(user)
            .is_some_and(|end| end <= self.elapsed)
    }

    /// How long the flag of `user`'s member list row has waved (flag banners, #1528): from the
    /// moment the pointer had rested on the row for [`BANNER_DWELL`] with the list still, on
    /// the animation clock; `None` before, and while the row is not hovered.
    #[must_use]
    pub fn member_flag_wave(&self, user: Snowflake) -> Option<f32> {
        let end = self.row_dwell_end(user)?;
        (end <= self.elapsed).then(|| self.elapsed.saturating_sub(end).as_secs_f32())
    }

    /// How long the cosmetics picker's samples have shown their flag waving, on the animation
    /// clock (the preview's start, [`State::follow_flag_preview`]).
    #[must_use]
    pub fn preview_flag_wave(&self) -> Option<f32> {
        self.flag_preview
            .map(|since| self.elapsed.saturating_sub(since).as_secs_f32())
    }

    /// The open cosmetics picker's samples wave a flag now (`Some` code) or not: a new one
    /// starts from the still at the window's clock read by `now`.
    pub fn follow_flag_preview(
        &mut self,
        flag: Option<fluxer_proto::models::FlagCode>,
        now: impl FnOnce() -> Duration,
    ) {
        match flag {
            Some(code) if self.flag_preview_code == Some(code) => {}
            Some(code) => {
                self.elapsed = now();
                self.flag_preview = Some(self.elapsed);
                self.flag_preview_code = Some(code);
            }
            None => {
                self.flag_preview = None;
                self.flag_preview_code = None;
            }
        }
    }

    /// When the hover of `user`'s member list row began ([`State::is_row_hovered`]): the
    /// row's own, else its avatar's; `None` while it is not hovered.
    fn row_since(&self, user: Snowflake) -> Option<Duration> {
        match self.row {
            Some((hovered, since)) if hovered == user => Some(since),
            _ => self
                .is_hovered(Hovered::Member(user))
                .then_some(self.hover_since),
        }
    }

    /// What the banner of `user`'s member list row draws at `scale` (member cosmetics plan,
    /// Task 27; spec §5.9): while `animate` ([`member_banner_animates`]), the pointer has
    /// rested on the row ([`State::row_dwelt`]) and its animation has loaded, the
    /// animation's frame since the rest ended (its first frame then); else the still frame,
    /// and nothing while that has not loaded. A still banner has no animation and always
    /// draws its still.
    #[must_use]
    pub fn member_banner(
        &self,
        banner: &RowBanner,
        user: Snowflake,
        scale: f32,
        animate: bool,
    ) -> Option<&Handle> {
        let playing = banner
            .animated_at(scale)
            .filter(|_| animate)
            .zip(self.row_dwell_end(user))
            .filter(|(_, since)| *since <= self.elapsed)
            .and_then(|(url, since)| {
                let picture = self.images.picture(url)?;
                // Loaded after the hover began, it starts when it arrived: the time it took
                // to load is not played through.
                let since = match &self.banner_arrived {
                    Some((arrived, at)) if arrived == url => since.max(*at),
                    _ => since,
                };
                Some(picture.frame_at(self.elapsed.saturating_sub(since)))
            });
        playing.or_else(|| self.images.get(banner.still_at(scale)))
    }

    /// What a banner picture of the Banners tab draws (member cosmetics plan Task 31): while
    /// `animate` and the animation at `animated` has loaded, its frame since `target`'s
    /// hover began, or since it arrived when it arrived after that (the time it took to load
    /// is not played through, as [`State::member_banner`]); else the still picture at
    /// `still`, once loaded (UI review finding 3).
    #[must_use]
    pub fn hovered_banner(
        &self,
        still: &Url,
        animated: Option<&Url>,
        target: Hovered,
        animate: bool,
    ) -> Option<Handle> {
        let playing = animated
            .filter(|_| animate && self.is_hovered(target))
            .and_then(|url| {
                let picture = self.images.picture(url)?;
                let since = match &self.banner_arrived {
                    Some((arrived, at)) if arrived == url => self.hover_since.max(*at),
                    _ => self.hover_since,
                };
                Some(picture.frame_at(self.elapsed.saturating_sub(since)).clone())
            });
        playing.or_else(|| self.images.get(still).cloned())
    }

    /// The open cosmetics picker's sample rows now play `animation` ([`picker_animation_wanted`],
    /// read by the shell on each request): a new one starts from its first frame, at the
    /// window's clock read by `now` (the clock stands still while nothing plays, so
    /// [`State::elapsed`] is refreshed first, as for a hover); the same one goes on; `None`
    /// forgets it (the picker closed, the banner is a still, or nothing may animate).
    pub fn follow_preview(&mut self, animation: Option<Url>, now: impl FnOnce() -> Duration) {
        match animation {
            Some(url)
                if self
                    .preview
                    .as_ref()
                    .is_some_and(|(playing, _)| *playing == url) => {}
            Some(url) => {
                self.elapsed = now();
                self.preview = Some((url, self.elapsed));
            }
            None => self.preview = None,
        }
    }

    /// What the cosmetics picker's sample rows draw: while `animated` is the animation they
    /// play ([`State::follow_preview`]) and it has loaded, its frame since they began to play
    /// it, or since it arrived when it arrived after that (the time it took to load is not
    /// played through), looping; else the still picture at `still`, once loaded.
    #[must_use]
    pub fn preview_banner(&self, still: &Url, animated: Option<&Url>) -> Option<Handle> {
        let playing = animated
            .zip(self.preview.as_ref())
            .filter(|(url, (playing, _))| *url == playing)
            .and_then(|(url, (_, since))| {
                let picture = self.images.picture(url)?;
                let since = match &self.banner_arrived {
                    Some((arrived, at)) if arrived == url => (*since).max(*at),
                    _ => *since,
                };
                Some(picture.frame_at(self.elapsed.saturating_sub(since)).clone())
            });
        playing.or_else(|| self.images.get(still).cloned())
    }

    /// The banner animation at `url` arrived (the shell tells it when the load lands, with
    /// [`State::elapsed`] read from the window's clock first): [`State::member_banner`]
    /// plays it from its first frame from now, not from the hover's start.
    pub fn banner_arrived(&mut self, url: Url) {
        self.banner_arrived = Some((url, self.elapsed));
    }

    /// Keeps the soundboard's animations to `wanted` ([`soundboard_animations`]): those of
    /// tiles scrolled away, of a popout that closed and of effects that ended are dropped
    /// now, loaded or loading (#1525). The shell calls it after `Images::request_all`, which
    /// keeps whatever another surface still shows.
    pub fn retain_soundboard_animations(&mut self, wanted: &[Url]) {
        let mut tracked = std::mem::take(&mut self.soundboard_animations);
        self.images.retain_tracked(&mut tracked, wanted);
        tracked.extend(wanted.iter().cloned());
        self.soundboard_animations = tracked;
    }

    /// How many of the soundboard's animations are decoded and held.
    #[must_use]
    pub fn soundboard_animations_decoded(&self) -> usize {
        self.soundboard_animations
            .iter()
            .filter(|url| self.images.picture(url).is_some())
            .count()
    }

    /// The clock of an animation: from the start of the hover for a hovered one, the window's
    /// clock for one that plays on its own.
    fn clock(&self, hovered: bool) -> Duration {
        if hovered {
            self.elapsed.saturating_sub(self.hover_since)
        } else {
            self.elapsed
        }
    }

    /// What the avatar widget draws for `avatar`, animated when `animate`.
    #[must_use]
    pub fn avatar(&self, avatar: &Avatar, animate: Animate) -> avatar::Source {
        avatar::source(
            &self.images,
            avatar,
            animate.on(),
            self.clock(animate.hovered()),
        )
    }

    /// The handle to draw for a media image (guild icon, banner), when it has loaded.
    #[must_use]
    pub fn image(&self, image: &MediaImage, animate: Animate) -> Option<Handle> {
        avatar::picture(
            &self.images,
            image,
            animate.on(),
            self.clock(animate.hovered()),
        )
    }
}

/// Whether, and why, an image plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Animate {
    No,
    /// Because it is hovered: the animation starts with the hover.
    Hovered,
    /// On its own (speaking, autoplay).
    Playing,
}

impl Animate {
    #[must_use]
    pub fn hovered_if(hovered: bool) -> Self {
        if hovered { Self::Hovered } else { Self::No }
    }

    #[must_use]
    pub fn playing_if(playing: bool) -> Self {
        if playing { Self::Playing } else { Self::No }
    }

    #[must_use]
    pub fn on(self) -> bool {
        self != Self::No
    }

    fn hovered(self) -> bool {
        self == Self::Hovered
    }
}

/// Whether the guild banner plays: `gif_auto_play`, or hovered.
#[must_use]
pub fn banner_animates(app: &App, state: &State) -> Animate {
    gif_animates(app, state, Hovered::Banner)
}

/// Whether the open profile's banner plays: `gif_auto_play`, or hovered.
#[must_use]
pub fn profile_banner_animates(app: &App, state: &State) -> Animate {
    gif_animates(app, state, Hovered::ProfileBanner)
}

// Settings plan Task 19: the system's reduced-motion setting, as the shell last read it
// from its source (`app::read_reduced_motion`), for the views built and updated on this
// thread.
thread_local! {
    static SYSTEM_REDUCED_MOTION: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

/// The system's reduced-motion setting as the shell last read it: `None` while nothing
/// answers (no reader injected in `Services::reduced_motion`, or one the desktop gave
/// nothing), and then "Reduce motion" decides and the sync switch is shown disabled.
#[must_use]
pub fn system_reduced_motion() -> Option<bool> {
    SYSTEM_REDUCED_MOTION.get()
}

/// Makes `answer` the [`system_reduced_motion`] of this thread. The shell calls it when it
/// reads its source; tests call it in place of a desktop.
pub fn set_system_reduced_motion(answer: Option<bool>) {
    SYSTEM_REDUCED_MOTION.set(answer);
}

/// The animation table every animated emoji, GIF and sticker follows: the one source
/// (`settings_pages::motion` with [`system_reduced_motion`]).
#[must_use]
pub fn motion(app: &App) -> flaxative_core::settings::accessibility::Motion {
    flaxative_core::selectors::settings_pages::motion(app, system_reduced_motion())
}

/// Shared wheel animation preference for the ordinary and virtual scrolling entrypoints.
#[must_use]
pub fn smooth_scrolling(app: &App) -> bool {
    flaxative_core::selectors::settings_pages::smooth_scrolling(app, system_reduced_motion())
}

/// Whether motion is reduced (the system's setting while syncing, else "Reduce motion").
#[must_use]
pub fn reduced_motion(app: &App) -> bool {
    motion(app).reduced_motion
}

/// `getAnimatedMediaPlaybackAllowed`: the window has the focus, or "Stay fully interactive
/// when unfocused" is on.
#[must_use]
pub fn playback_allowed(app: &App) -> bool {
    app.machine.ui.window_focused || playback_allowed_unfocused(app)
}

/// "Stay fully interactive when unfocused": what plays and is hovered goes on behind another
/// window.
#[must_use]
pub fn playback_allowed_unfocused(app: &App) -> bool {
    flaxative_core::selectors::settings_pages::accessibility(app).stay_interactive_when_unfocused
}

/// "Play animated emojis" (Settings → Accessibility → Animation), under reduced motion and
/// while playback is allowed: whether animated custom emoji play by themselves. On while the
/// account has no settings, the server's default.
#[must_use]
pub fn animate_emoji(app: &App) -> bool {
    playback_allowed(app) && motion(app).animate_emoji
}

/// "Automatically play GIFs when Fluxer is focused", under reduced motion and while playback
/// is allowed.
#[must_use]
pub fn gif_auto_play(app: &App) -> bool {
    playback_allowed(app) && motion(app).gif_auto_play
}

/// "Sticker animations" under reduced motion (`useShouldAnimate({kind: 'sticker'})`):
/// always, while `hovered`, or never; nothing while playback is not allowed.
#[must_use]
pub fn sticker_animates(app: &App, hovered: bool) -> bool {
    use flaxative_core::settings::accessibility::StickerAnimation;
    playback_allowed(app)
        && match motion(app).animate_stickers {
            StickerAnimation::Always => true,
            StickerAnimation::OnInteraction => hovered,
            StickerAnimation::Never => false,
        }
}

/// The animated custom emoji of a sound shown as playing plays (#1525): the emoji after a
/// member's name in the voice sidebar and over their call tile while their sound's effect
/// shows, and the popout's tile of that sound. As long as it shows, whatever "Play animated
/// emojis" says, unless motion is reduced or playback is not allowed (the window is not
/// active).
#[must_use]
pub fn sound_playing_animates(app: &App) -> bool {
    playback_allowed(app) && !reduced_motion(app)
}

/// A speaking participant's avatar plays (`AvatarWithPresence.tsx:53-80`), unless motion is
/// reduced.
#[must_use]
pub fn speaking_animates(app: &App, speaking: bool) -> bool {
    speaking && !reduced_motion(app)
}

/// `useAnimatedImageUrl({kind: 'gif'})`: autoplay with the synced setting, else on hover.
fn gif_animates(app: &App, state: &State, target: Hovered) -> Animate {
    if gif_auto_play(app) {
        Animate::Playing
    } else {
        Animate::hovered_if(state.is_hovered(target))
    }
}

/// The still images of a rail group of an account that is not shown (multi-instance plan
/// Task 20): its guild icons and its unread DMs' pictures. Its items are never drawn under
/// the pointer ([`guild_rail`](super::guild_rail)), so nothing of it plays. The shown
/// account's group is in [`wanted`].
#[must_use]
pub fn rail_group_wanted(group: &super::RailGroup) -> Vec<Url> {
    let mut still: Vec<Url> = group
        .guilds
        .iter()
        .filter_map(|guild| guild.icon.as_ref().map(|icon| icon.still.clone()))
        .collect();
    let mut add_avatar = |avatar: &Avatar| {
        if let Avatar::Remote(image) = avatar {
            still.push(image.still.clone());
        }
    };
    for row in &group.rail_dms {
        match &row.avatar {
            flaxative_core::selectors::DmAvatar::User(avatar) => add_avatar(avatar),
            flaxative_core::selectors::DmAvatar::GroupIcon(icon) => {
                add_avatar(&Avatar::Remote(icon.clone()));
            }
            flaxative_core::selectors::DmAvatar::Cluster(members) => {
                members.iter().for_each(&mut add_avatar);
            }
        }
    }
    still
}

/// The URLs the main screen shows now, still ones first, then the animated variants of
/// what plays. The shell requests each (the store of images loads a URL once) after every
/// snapshot and hover change; the animated ones are also kept in [`State::playing`].
#[must_use]
pub fn wanted(model: &MainModel, app: &App, local: &crate::app::Local) -> (Vec<Url>, Vec<Url>) {
    let state = &local.media;
    let mut still: Vec<Url> = Vec::new();
    let mut animated: Vec<Url> = Vec::new();
    let mut add_image = |image: &MediaImage, animate: bool| {
        still.push(image.still.clone());
        if let Some(url) = image.animated.as_ref().filter(|_| animate) {
            animated.push(url.clone());
        }
    };

    for guild in &model.guilds {
        if let Some(icon) = &guild.icon {
            add_image(icon, state.is_hovered(Hovered::Guild(guild.id)));
        }
    }
    if let Some(banner) = &model.sidebar.banner {
        // Still once scrolled away (#208).
        let collapsed = super::sidebar::banner_collapsed(
            &model.sidebar,
            &local.sidebar,
            app.ui.selected_guild,
            state.window_height,
        );
        add_image(banner, banner_animates(app, state).on() && !collapsed);
    }
    // The open quick switcher's avatars and icons (Daily use 35).
    for image in super::quick_switcher::images(app) {
        add_image(&image, false);
    }
    // The open inbox's community icons and DM pictures (#395).
    for image in super::inbox::images(app) {
        add_image(&image, false);
    }
    let mut add_avatar = |avatar: &Avatar, animate: bool| {
        if let Avatar::Remote(image) = avatar {
            add_image(image, animate);
        }
    };
    let list = model
        .sidebar
        .dms
        .iter()
        .flatten()
        .map(|row| (row, Hovered::Dm(row.channel_id)));
    let rail = model
        .rail_dms
        .iter()
        .map(|row| (row, Hovered::RailDm(row.channel_id)));
    for (row, target) in rail.chain(list) {
        match &row.avatar {
            flaxative_core::selectors::DmAvatar::User(avatar) => {
                add_avatar(avatar, state.is_hovered(target));
            }
            flaxative_core::selectors::DmAvatar::GroupIcon(icon) => {
                add_avatar(&Avatar::Remote(icon.clone()), false);
            }
            flaxative_core::selectors::DmAvatar::Cluster(members) => {
                for member in members {
                    add_avatar(member, false);
                }
            }
        }
    }
    // Only drawn guild rows in avatars mode demand these short-lived, still images.
    for section in &model.sidebar.sections {
        let collapsed = section
            .category_id
            .is_some_and(|id| flaxative_core::notif_settings::is_collapsed(app, id));
        for channel in &section.channels {
            if collapsed
                && !channel.visible_when_collapsed(
                    crate::theme::icons::is_voice(channel.icon)
                        && super::voice_participants::client_in(app, channel.id),
                )
            {
                continue;
            }
            if let Some(indicator) = &channel.typing {
                for avatar in &indicator.avatars {
                    add_avatar(avatar, false);
                }
            }
        }
    }
    // The open "Select friends" modal's friends.
    if let Some(picker) = super::dms::friend_picker::model(app, &local.account.dms.query) {
        for avatar in super::dms::friend_picker::avatars(&picker) {
            add_avatar(&avatar, false);
        }
    }
    // The invite modal's friends and groups (Daily use 34b).
    for avatar in super::modals::invite::avatars(app, &local.account.invite) {
        add_avatar(&avatar, false);
    }
    // The friends page's rows, and Settings → "Blocked users" (Daily use 33).
    for avatar in super::friends::avatars(app, &local.account.friends, state.window_width) {
        add_avatar(&avatar, false);
    }
    if app.ui.settings.is_some() {
        for row in flaxative_core::social::blocked_users(app).rows {
            add_avatar(&row.avatar, false);
        }
    }
    // Community settings: the Bans and Invites tabs' rows, "Ban details" (Server
    // administration 24).
    // The members page's rows (Server administration 28).
    for avatar in super::members_page::avatars(app) {
        add_avatar(&avatar, false);
    }
    for avatar in crate::screens::entity_settings::guild::avatars(app) {
        add_avatar(&avatar, false);
    }
    // Channel settings: the Invites tab's rows (Server administration 30).
    for avatar in crate::screens::entity_settings::channel::avatars(app) {
        add_avatar(&avatar, false);
    }
    add_avatar(&model.user.avatar, state.is_hovered(Hovered::UserArea));
    // The member list's rows near its viewport only (member cosmetics spec §7): a list of
    // thousands asks for a few screens of pictures.
    let near = near_viewport(model, local);
    for member in &near {
        add_avatar(&member.avatar, state.is_row_hovered(member.user_id));
    }
    // The 16 px avatars of the Activity section's cards near the viewport (§7.8), still.
    for member in near_cards(model, local) {
        add_avatar(&member.avatar, false);
    }
    for (message_id, avatar) in super::messages::author_avatars(app, &local.account.messages) {
        add_avatar(&avatar, state.is_hovered(Hovered::Message(message_id)));
    }
    for (avatar, speaking) in super::voice_participants::avatars(app, &local.sidebar.voice) {
        add_avatar(&avatar, speaking_animates(app, speaking));
    }
    for (avatar, speaking) in super::call::avatars(app) {
        add_avatar(&avatar, speaking_animates(app, speaking));
    }
    if let Some(channel_id) =
        super::voice_chat::preview_channel(app, local.account.voice_chat_preview)
    {
        for (_, avatar) in super::call::preview_participants(app, channel_id) {
            add_avatar(&avatar, false);
        }
    }
    for (avatar, speaking) in super::calls::avatars(app) {
        add_avatar(&avatar, speaking_animates(app, speaking));
    }
    // The 16 px avatars of reply lines and of the reactors modal (#211, Text chat 24).
    let (content_avatars, reaction_emoji) = super::messages::content_images(app);
    for avatar in &content_avatars {
        add_avatar(avatar, false);
    }
    if let Some(popout) = flaxative_core::selectors::profile::popout(app) {
        add_avatar(&popout.avatar, true);
        if let Some(banner) = &popout.banner {
            add_image(banner, profile_banner_animates(app, state).on());
        }
        if let flaxative_core::selectors::profile::MemberSince::Guild {
            guild_icon: Some(icon),
            ..
        } = &popout.member_since
        {
            add_image(icon, false);
        }
        // Its badges and custom status emoji (Daily use 38), and its bio's emoji (#295).
        still.extend(super::profile_modal::badge_urls(&popout));
        still.extend(super::status_popout::wanted(app, [popout.user_id]));
        if let Some(bio) = &popout.bio {
            still.extend(super::profile_popout::bio_emoji_urls(app, bio));
        }
    }
    still.extend(flaxative_core::selectors::profile::cached_badge_images(app));
    // Settings → Profile's preview card: the own avatar, banner and badges (Profile plan,
    // Task 9).
    if app.ui.settings == Some(flaxative_core::SettingsTab::MyProfile) {
        let preview = flaxative_core::selectors::profile_edit::preview(app);
        if let Avatar::Remote(image) = &preview.avatar {
            still.push(image.still.clone());
            animated.extend(image.animated.clone());
        }
        if let Some(banner) = &preview.banner {
            still.push(banner.still.clone());
            if profile_banner_animates(app, state).on() {
                animated.extend(banner.animated.clone());
            }
        }
        still.extend(super::profile_modal::badge_urls(&preview));
        // In a community scope the card is the own popout in that community (Community
        // profiles 11, #1092): its avatar and banner above are the member's (or the global
        // ones), and it names the community with its icon.
        if let flaxative_core::selectors::profile::MemberSince::Guild {
            guild_icon: Some(icon),
            ..
        } = &preview.member_since
        {
            still.push(icon.still.clone());
        }
        // The communities' icons of "Profile type" (Community profiles 10, #1092), still.
        still.extend(
            flaxative_core::selectors::profile_edit::scope_row(app)
                .communities
                .into_iter()
                .filter_map(|community| community.icon.map(|icon| icon.still)),
        );
        // The art of the "Badges" section's rows (#1095).
        if let flaxative_core::selectors::profile_edit::BadgesSection::Loaded(rows) =
            flaxative_core::selectors::profile_edit::page(app).badges
        {
            still.extend(
                rows.iter()
                    .filter_map(|row| row.badge.image.as_deref())
                    .filter_map(|url| Url::parse(url).ok()),
            );
        }
    }
    // The cosmetics picker's sample rows: the user's avatar in the community, or their own
    // on the Profile card (member cosmetics plan Task 30).
    if let Some(guild) = picker_open(app, local) {
        still.extend(super::cosmetics_picker::sample_avatar(app, guild));
    }
    // The full profile modal (Daily use 38).
    let (modal_still, modal_animated) = super::profile_modal::wanted(app, local);
    still.extend(modal_still);
    animated.extend(modal_animated);

    // The emoji of the open channel's messages (Text chat 8) and of their reactions.
    if let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth {
        use crate::widgets::message_content::reactions;
        let play = animate_emoji(app);
        for emoji in &reaction_emoji {
            let emoji = reactions::to_widget_emoji(emoji);
            still.extend(crate::widgets::emoji::url(
                &emoji,
                endpoints,
                reactions::EMOJI_SIZE,
                false,
            ));
        }
        // The pills' animated emoji play with the setting, or while hovered.
        if reactions::visible(app) {
            for (message, emoji) in super::messages::reacted_emoji(app) {
                let hovered = matches!(
                    (&emoji, state.hovered_reaction(message)),
                    (flaxative_core::chat::EmojiRef::Custom { id, .. }, Some((hovered, _))) if *id == hovered
                );
                if reactions::animates(play, hovered) {
                    let emoji = reactions::to_widget_emoji(&emoji);
                    animated.extend(
                        crate::widgets::emoji::url(&emoji, endpoints, reactions::EMOJI_SIZE, true)
                            .filter(|_| {
                                matches!(
                                    emoji,
                                    crate::widgets::emoji::EmojiRef::Custom { animated: true, .. }
                                )
                            }),
                    );
                }
            }
        }
        // The thread open in the side panel has a message view of its own.
        // The mention pills' names are those of the open channel's guild (the side panel's
        // thread is in it too).
        let guild = app
            .ui
            .selected_channel
            .and_then(|channel| app.channels.by_id.get(&channel))
            .and_then(|channel| channel.guild_id);
        let roles = guild
            .and_then(|guild| app.guilds.by_id.get(&guild))
            .map(|record| &record.roles);
        for nodes in local
            .account
            .messages
            .parsed_nodes()
            .chain(local.account.threads.panel.chat.parsed_nodes())
        {
            still.extend(crate::widgets::rich_text::wanted(nodes, endpoints));
            // The emoji in the names of the mentioned users and roles, drawn as images in
            // their pills (#655, #1566).
            let (users, mentioned_roles) = crate::widgets::rich_text::mentions(nodes);
            let names = users
                .into_iter()
                .map(|user| flaxative_core::selectors::members::display_name(app, user, guild))
                .chain(mentioned_roles.into_iter().filter_map(|role| {
                    roles
                        .and_then(|roles| roles.get(&role))
                        .map(|role| role.name.clone())
                }));
            for name in names.filter(|name| !name.is_ascii()) {
                still.extend(crate::widgets::emoji_text::wanted(&name, endpoints));
            }
            if play {
                animated.extend(crate::widgets::rich_text::wanted_animated(nodes, endpoints));
            }
        }
    }
    // The attachments and stickers of the open channel's messages and of the thread open in
    // the side panel, and the lightbox's picture (Text chat 22); the images of their embeds
    // (Text chat 23).
    for channel in super::messages::shown_channels(app) {
        use crate::widgets::message_content::{MediaPolicy, attachments, sticker};
        let Some(messages) = app.messages.by_channel.get(&channel) else {
            continue;
        };
        let view = if Some(channel) == app.ui.selected_channel {
            &local.account.messages
        } else {
            &local.account.threads.panel.chat
        };
        let ctx = attachments::Ctx {
            revealed: view.revealed_attachments(),
            now_unix: local.account.messages.now_unix,
            policy: MediaPolicy::default(),
        };
        let guild = app
            .channels
            .by_id
            .get(&channel)
            .and_then(|channel| channel.guild_id);
        let mut icons_of = std::collections::HashSet::new();
        for record in messages.items.values() {
            let message = &record.message;
            // The role icons after the authors' names (#210), once per author.
            if let Some(guild) = guild
                && icons_of.insert(message.author.id)
                && let Some(icon) = flaxative_core::selectors::members::member_role_icon(
                    app,
                    guild,
                    message.author.id,
                    2 * 20,
                )
            {
                still.push(icon.image.url().clone());
            }
            let (pictures, playing) = crate::widgets::message_content::embed::wanted(app, message);
            still.extend(pictures);
            animated.extend(playing);
            if message.attachments.is_empty() && message.sticker_items.is_empty() {
                continue;
            }
            let hovered = state.is_hovered(Hovered::Message(message.id));
            let model = attachments::model(app, message, &ctx);
            let (pictures, playing) =
                attachments::wanted(&model, attachments::gifs_play(app, hovered));
            still.extend(pictures);
            animated.extend(playing);
            let (pictures, playing) = sticker::wanted(app, message, hovered);
            still.extend(pictures);
            animated.extend(playing);
        }
    }
    match super::media_viewer::wanted(app) {
        Some((url, true)) => animated.push(url),
        Some((url, false)) => still.push(url),
        None => {}
    }
    // The invite cards' and the accept modal's guild icons and inviters' avatars (#632).
    still.extend(crate::widgets::message_content::invite::wanted(app));
    // The role icons of the member list's group headers (#210).
    match &model.members {
        Some(super::model::Members::Community(list)) => still.extend(
            list.headers
                .iter()
                .filter_map(|header| header.icon.as_ref())
                .map(|icon| icon.image.url().clone()),
        ),
        Some(super::model::Members::GroupDm(groups)) => still.extend(
            groups
                .iter()
                .filter_map(|group| group.icon.as_ref())
                .map(|icon| icon.image.url().clone()),
        ),
        None => {}
    }
    // The soundboard popout: guild icons, the tiles' emoji, a dialog's emoji (Text chat 59);
    // the animations of the tiles in view that play (#1525).
    still.extend(super::soundboard::wanted(app, &local.soundboard));
    animated.extend(super::soundboard::wanted_animated(app, &local.soundboard));
    // The emoji of the sounds just played: over the call tiles and in the sidebar's rows,
    // animated while they play (#1525).
    still.extend(super::soundboard::effect::wanted(app));
    animated.extend(super::soundboard::effect::wanted_animated(app));
    // The composer's autocomplete popup: emoji, stickers and 24 px member avatars (#211).
    if let Some(channel) = app.ui.selected_channel {
        still.extend(super::composer::wanted(app, channel));
        animated.extend(super::composer::wanted_animated(app, channel));
    }
    // The animated quick reactions of the hover bar and the context menu (#535), in the
    // channel's view and the thread panel's.
    for view in [&local.account.messages, &local.account.threads.panel.chat] {
        animated.extend(super::messages::actions_wanted_animated(app, view, state));
    }
    // The expression picker's cells in view (Text chat 27).
    still.extend(super::expressions::wanted(app, &local.expressions));
    // The GIF picker's previews in view play (Text chat 28).
    animated.extend(super::expressions::wanted_animated(app, &local.expressions));
    // The forum's cards: their pictures, the tags' and the default reaction's emoji (Text
    // chat 45).
    still.extend(super::forum::wanted(app));
    // The emoji in the names of guilds, channels, threads, forum posts and DMs (#622).
    still.extend(name_emoji(app));
    // The custom status emoji of the user area, the status popout and the member list, and
    // the custom status modal's (Daily use 32).
    let me = app.session.user().map(|me| me.id);
    still.extend(super::status_popout::wanted(app, me));
    // A row's custom status is the one its own list entry carried (#1537).
    still.extend(super::status_popout::wanted_of(
        app,
        near.iter()
            .filter_map(|member| member.custom_status.as_ref()),
    ));
    // The emoji of the DM list's custom statuses (#600).
    still.extend(super::status_popout::wanted_of(
        app,
        model
            .sidebar
            .dms
            .iter()
            .flatten()
            .filter_map(|row| row.custom_status.as_ref()),
    ));
    if let (Some(form), Some(endpoints)) = (
        local.account.status.custom_status.as_ref(),
        super::status_popout::endpoints(app),
    ) {
        still.extend(form.emoji.iter().filter_map(|emoji| {
            crate::widgets::emoji::url(
                &crate::widgets::message_content::reactions::to_widget_emoji(emoji),
                endpoints,
                crate::widgets::emoji::INLINE_SIZE,
                false,
            )
        }));
    }
    // The badges of the community tag chips (#1530): one per community whose tag a user
    // the client holds wears, still; and the open tag card's icon.
    if let Some(endpoints) = super::status_popout::endpoints(app) {
        use crate::widgets::tag_chip::{ChipSize, badge_emoji};
        for badge in flaxative_core::guild_tags::badges_shown(app) {
            still.extend(crate::widgets::emoji::url(
                &badge_emoji(&badge),
                endpoints,
                ChipSize::Cozy.badge(),
                false,
            ));
        }
    }
    still.extend(super::tag_card::wanted(
        app,
        local.account.tag_card.as_ref(),
    ));
    // Community settings → Tag: the badge picker's emoji and the chosen badge.
    still.extend(crate::screens::entity_settings::guild::tag::wanted(
        app,
        &local.account.guild_settings.tag,
    ));
    // Community settings → Overview: "Choose a GIF"'s previews in view, playing as the
    // expression picker's (#1568).
    let (gifs, playing) = crate::screens::entity_settings::guild::overview::gif_wanted(
        app,
        &local.account.guild_settings.overview,
    );
    still.extend(gifs);
    animated.extend(playing);
    // Settings → Profile: "Choose a GIF"'s previews (#1097).
    let (gifs, playing) =
        crate::screens::settings::profile::gif_wanted(app, &local.settings.profile);
    still.extend(gifs);
    animated.extend(playing);
    // Community settings → Soundboard: the sounds' emoji and its dialogs' (#1573), the
    // animated ones playing under the emoji picker grid's rule.
    still.extend(crate::screens::entity_settings::guild::soundboard::wanted(
        app,
        &local.account.guild_settings.soundboard,
    ));
    animated.extend(
        crate::screens::entity_settings::guild::soundboard::wanted_animated(
            app,
            &local.account.guild_settings.soundboard,
        ),
    );
    still.sort();
    still.dedup();
    animated.sort();
    animated.dedup();
    (still, animated)
}

/// Whether the right pane is visible, accounting for the split's active side and narrow
/// fallback state.
#[must_use]
pub fn split_right_visible(tabs: &flaxative_core::desktop_tabs::DesktopTabs) -> bool {
    tabs.enabled
        && tabs.split.is_some_and(|split| {
            tabs.active == Some(split.left) && (!tabs.split_is_narrow || tabs.split_narrow_right)
        })
}

/// The media requested by one visible split-pane message list. This deliberately follows
/// only that channel's loaded messages and its own parsed/revealed state; the shell shares
/// the normal image cache when it adds these URLs to the frame's single request sweep.
#[must_use]
pub fn split_messages_wanted(
    app: &App,
    channel: Snowflake,
    view: &super::messages::State,
    visible: bool,
) -> (Vec<Url>, Vec<Url>) {
    let Some(messages) = visible
        .then(|| app.messages.by_channel.get(&channel))
        .flatten()
    else {
        return (Vec::new(), Vec::new());
    };
    let guild = super::messages::guild_of(app, channel);
    let mut still = Vec::new();
    let mut animated = Vec::new();
    still.extend(super::composer::wanted(app, channel));
    animated.extend(super::composer::wanted_animated(app, channel));

    for (_, avatar) in super::messages::author_avatars_in_channel(app, channel) {
        if let Avatar::Remote(image) = avatar {
            still.push(image.still);
        }
    }
    let mut content_avatars = Vec::new();
    let mut reaction_emoji = Vec::new();
    super::messages::content_images_of(
        app,
        messages,
        guild,
        &mut content_avatars,
        &mut reaction_emoji,
    );
    for avatar in content_avatars {
        if let Avatar::Remote(image) = avatar {
            still.push(image.still);
        }
    }

    if let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth {
        for nodes in view.parsed_nodes() {
            still.extend(crate::widgets::rich_text::wanted(nodes, endpoints));
            if animate_emoji(app) {
                animated.extend(crate::widgets::rich_text::wanted_animated(nodes, endpoints));
            }
            let (users, roles) = crate::widgets::rich_text::mentions(nodes);
            let names = users
                .into_iter()
                .map(|user| flaxative_core::selectors::members::display_name(app, user, guild))
                .chain(roles.into_iter().filter_map(|role| {
                    guild
                        .and_then(|guild| app.guilds.by_id.get(&guild))
                        .and_then(|record| record.roles.get(&role))
                        .map(|role| role.name.clone())
                }));
            for name in names.filter(|name| !name.is_ascii()) {
                still.extend(crate::widgets::emoji_text::wanted(&name, endpoints));
            }
        }
        for emoji in &reaction_emoji {
            let emoji = crate::widgets::message_content::reactions::to_widget_emoji(emoji);
            still.extend(crate::widgets::emoji::url(
                &emoji,
                endpoints,
                crate::widgets::message_content::reactions::EMOJI_SIZE,
                false,
            ));
        }
    }

    let mut role_icons = std::collections::HashSet::new();
    for record in messages.items.values() {
        let message = &record.message;
        if let Some(guild) = guild
            && role_icons.insert(message.author.id)
            && let Some(icon) = flaxative_core::selectors::members::member_role_icon(
                app,
                guild,
                message.author.id,
                40,
            )
        {
            still.push(icon.image.url().clone());
        }
        let (pictures, playing) = crate::widgets::message_content::embed::wanted(app, message);
        still.extend(pictures);
        animated.extend(playing);

        use crate::widgets::message_content::{MediaPolicy, attachments, sticker};
        let ctx = attachments::Ctx {
            revealed: view.revealed_attachments(),
            now_unix: view.now_unix,
            policy: MediaPolicy::default(),
        };
        let model = attachments::model(app, message, &ctx);
        let (pictures, playing) = attachments::wanted(&model, attachments::gifs_play(app, false));
        still.extend(pictures);
        animated.extend(playing);
        let (pictures, playing) = sticker::wanted(app, message, false);
        still.extend(pictures);
        animated.extend(playing);
    }
    still.sort();
    still.dedup();
    animated.sort();
    animated.dedup();
    (still, animated)
}

/// The flag rasters the screen draws (flag banners, #1528): the open picker's samples first,
/// then the member list's rows in and near its viewport that wear a flag, nearest the
/// viewport's middle first (the rows on screen before those above and below it), each at its
/// row's texture size. Empty without the capability (no row carries a flag).
#[must_use]
pub fn flags_wanted(
    model: &MainModel,
    app: &App,
    local: &crate::app::Local,
) -> Vec<crate::widgets::flag_banner::raster::Key> {
    use crate::widgets::flag_banner::texture_for_row;
    let mut keys = Vec::new();
    if let Some(code) = picker_flag(app, local) {
        let size = texture_for_row(iced::Size::new(
            super::member_list::ROW_WIDTH,
            super::member_list::PLAIN_ROW_HEIGHT,
        ));
        // Both themes: the samples show the window's and the other.
        keys.push((code, size.0, size.1, false));
        keys.push((code, size.0, size.1, true));
    }
    let light = crate::theme::palette::is_light(&crate::theme::palette::view_theme());
    for member in near_viewport_by_distance(model, local) {
        if let Some(code) = member
            .cosmetics
            .as_ref()
            .and_then(|cosmetics| cosmetics.flag)
        {
            let size = texture_for_row(iced::Size::new(
                super::member_list::ROW_WIDTH,
                super::member_list::row_height(member, members_kind(model)),
            ));
            let key = (code, size.0, size.1, light);
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

/// The flag the open cosmetics picker's samples show, if any.
#[must_use]
pub fn picker_flag(app: &App, local: &crate::app::Local) -> Option<fluxer_proto::models::FlagCode> {
    let guild = picker_open(app, local)?;
    let state = match guild {
        Some(_) => &local.account.community_profile.picker,
        None => &local.settings.profile.name_style,
    };
    super::cosmetics_picker::preview_flag(app, state, guild)
}

/// The rasterisations the flags the screen draws ([`flags_wanted`]) need now, from the
/// bundled art (the shell calls it on each request pass and runs each job off the UI thread:
/// `Job::task`). Nothing is rasterised here, and nothing is requested.
pub fn prepare_flags(
    model: &MainModel,
    app: &App,
    local: &mut crate::app::Local,
) -> Vec<crate::widgets::flag_banner::raster::Job> {
    let keys = flags_wanted(model, app, local);
    let tones = crate::widgets::flag_banner::Tones::of(&crate::theme::palette::view_theme());
    local.media.flags.prepare(&keys, tones)
}

/// [`prepare_flags`] with every job run here, as the shell would deliver them (tests and
/// screenshots, which have no executor).
pub fn prepare_flags_now(model: &MainModel, app: &App, local: &mut crate::app::Local) {
    let keys = flags_wanted(model, app, local);
    let tones = crate::widgets::flag_banner::Tones::of(&crate::theme::palette::view_theme());
    local.media.flags.prepare_now(&keys, tones);
}

/// Whether a flag waves on screen now (flag banners, #1528): a member list row near the
/// viewport wearing a flag whose raster is ready, hovered and rested on with banners allowed
/// to animate ([`member_banner_animates`]); or the open picker's samples showing a flag while
/// banners may animate; and only while the wave can be drawn (`flag_banner::wave::available`:
/// the wgpu renderer, its objects not failed, `FLUXER_NO_FLAG_WAVE` not set). The shell runs
/// the animation clock only then.
#[must_use]
pub fn flag_waving(model: &MainModel, app: &App, local: &crate::app::Local) -> bool {
    // Only a wave actually drawn on the GPU needs the clock (the software renderer, a failed
    // pipeline and `FLUXER_NO_FLAG_WAVE` draw the still).
    if !crate::widgets::flag_banner::wave::available() {
        return false;
    }
    use crate::widgets::flag_banner::{Lookup, texture_for_row};
    let state = &local.media;
    let ready = |code, height| {
        let size = texture_for_row(iced::Size::new(super::member_list::ROW_WIDTH, height));
        let light = crate::theme::palette::is_light(&crate::theme::palette::view_theme());
        matches!(state.flags.lookup(&code, size, light), Lookup::Ready(_))
    };
    let row = near_viewport(model, local).into_iter().any(|member| {
        member
            .cosmetics
            .as_ref()
            .and_then(|cosmetics| cosmetics.flag)
            .is_some_and(|code| {
                member_banner_animates(app, state, member.user_id)
                    && state.member_flag_wave(member.user_id).is_some()
                    && ready(
                        code,
                        super::member_list::row_height(member, members_kind(model)),
                    )
            })
    });
    row || (picker_flag(app, local)
        .is_some_and(|code| ready(code, super::member_list::PLAIN_ROW_HEIGHT))
        && crate::screens::entity_settings::guild::banners::animation_allowed(app))
}

/// The soundboard's animations that play now: the popout's tiles in view and the effects
/// shown (#1525), as [`wanted`] asks for them.
#[must_use]
pub fn soundboard_animations(app: &App, local: &crate::app::Local) -> Vec<Url> {
    let mut urls = super::soundboard::wanted_animated(app, &local.soundboard);
    urls.extend(super::soundboard::effect::wanted_animated(app));
    urls.extend(
        crate::screens::entity_settings::guild::soundboard::wanted_animated(
            app,
            &local.account.guild_settings.soundboard,
        ),
    );
    urls
}

/// The most still banners the member list asks for at once. With [`request_banners`]
/// dropping those no longer asked for, it is also the most decoded (member cosmetics spec
/// §7: ≤ 40 distinct still banners decoded, ≤ 13 MB at 2x).
pub const MAX_STILL_BANNERS: usize = 40;

/// The still banners kept for the member list while "Edit community profile" is over it
/// (the picker takes the others).
pub const MEMBER_LIST_BANNERS: usize = 8;

/// Asks for the member list's banners ([`banners_wanted`]) through
/// `Images::request_restricted` (`RestrictedKind::NameplateStill`), after dropping the
/// banners asked for before and wanted no more (`Images::retain_still_banners`), so the
/// decoded ones stay within [`MAX_STILL_BANNERS`] however far the list is scrolled (review
/// of PR #1482). The shell calls it after `Images::request_all`, so the banners are in view
/// too.
pub fn request_banners(
    images: &mut Images,
    banners: &[Url],
) -> Vec<iced::Task<crate::images::Message>> {
    images.retain_still_banners(banners);
    banners
        .iter()
        .map(|url| images.request_restricted(url, crate::images::RestrictedKind::NameplateStill))
        .collect()
}

/// Whether the banner of `user`'s member list row plays (member cosmetics spec §5.9,
/// [Charles]): only while the row is hovered ([`State::is_row_hovered`]), never on its own
/// (`gif_auto_play` does not make it autoplay), not under reduced motion ([`reduced_motion`])
/// and not while playback is not allowed ([`playback_allowed`]: the window has lost the
/// focus).
#[must_use]
pub fn member_banner_animates(app: &App, state: &State, user: Snowflake) -> bool {
    state.is_row_hovered(user) && playback_allowed(app) && !reduced_motion(app)
}

/// The animation of the hovered member list row's banner (member cosmetics plan, Task 27):
/// the row near the viewport whose banner plays ([`member_banner_animates`]), at the size
/// [`banner_scale`] decodes it at (spec §7: at 1x height when the scale factor is 1). One
/// animation at a time: the pointer is over one row. `None` while no row plays, or the
/// hovered row's banner is still. Kept out of [`wanted`], whose URLs go through the ordinary
/// load: the shell asks for it through `Images::request_restricted`
/// (`RestrictedKind::NameplateAnimated`, [`request_banner_animation`]) and adds it to
/// [`State::playing`], which ticks the clock while it is loaded.
#[must_use]
pub fn banner_animation_wanted(
    model: &MainModel,
    app: &App,
    local: &crate::app::Local,
) -> Option<Url> {
    let state = &local.media;
    let scale = banner_scale(app, state);
    near_viewport(model, local).into_iter().find_map(|member| {
        let banner = member.cosmetics.as_ref()?.banner.as_ref()?;
        (member_banner_animates(app, state, member.user_id) && state.row_dwelt(member.user_id))
            .then(|| banner.animated_at(scale).cloned())
            .flatten()
    })
}

/// When the hovered member list row's banner animation becomes due, on the window's
/// animation clock: its row hovered and animating ([`member_banner_animates`]), its banner
/// animated, the pointer not yet rested on it for [`BANNER_DWELL`]. The shell wakes then
/// (the clock stands still while nothing plays) and asks for it. `None` when nothing waits.
#[must_use]
pub fn banner_dwell_due(
    model: &MainModel,
    app: &App,
    local: &crate::app::Local,
) -> Option<Duration> {
    let state = &local.media;
    let scale = banner_scale(app, state);
    near_viewport(model, local).into_iter().find_map(|member| {
        let cosmetics = member.cosmetics.as_ref()?;
        // A flag waves after the same rest (flag banners, #1528), whatever its banner.
        let flag = cosmetics.flag.is_some();
        let banner = cosmetics.banner.as_ref();
        if !flag
            && banner
                .and_then(|banner| banner.animated_at(scale))
                .is_none()
        {
            return None;
        }
        if !member_banner_animates(app, state, member.user_id) {
            return None;
        }
        state
            .row_dwell_end(member.user_id)
            .filter(|end| *end > state.elapsed)
    })
}

/// Every banner picture the screen asks for, as the shell hands them to [`request_banners`]
/// and [`request_banner_animation`]: the still pictures of the open Banners tab of community
/// settings first (member cosmetics plan Task 31), then [`banners_wanted`] (the cosmetics
/// picker's, Task 30, and the member list's, Task 26), at most [`MAX_STILL_BANNERS`] in all;
/// and the one animation that plays. Both go through one retention each, so no task's banner
/// is dropped as another's unwanted: a tab animation asked for apart from the row's was
/// dropped by the row's retention on every request and loaded again.
///
/// Which animation, when several want to play (one decoded at a time,
/// `Images::retain_animated_banners`): a hovered Banners tab picture's first (it can be
/// hovered only while the tab is drawn, over the main screen and its sheet, so it is what the
/// user points at); else the open picker's hovered "Your banner" card's; else the open
/// cosmetics picker's preview ([`picker_animation_wanted`]:
/// what the user is choosing and looking at, which plays without a hover); else the hovered
/// member list row's ([`banner_animation_wanted`], Task 27), which the picker's preview wins
/// over: a row behind the modal sheet keeps the hover its exit never cleared, and Settings,
/// where the "Name style" card is, hides the list.
#[must_use]
pub fn banners_to_request(
    model: &MainModel,
    app: &App,
    local: &crate::app::Local,
) -> (Vec<Url>, Option<Url>) {
    let (mut still, tab_animated) =
        crate::screens::entity_settings::guild::banners::wanted(app, &local.media);
    // Moderation's blocked banners (UI review finding 7).
    for url in crate::screens::entity_settings::guild::moderation::wanted(app, &local.media) {
        if !still.contains(&url) {
            still.push(url);
        }
    }
    for url in banners_wanted(model, app, local) {
        if still.len() >= MAX_STILL_BANNERS {
            break;
        }
        if !still.contains(&url) {
            still.push(url);
        }
    }
    still.truncate(MAX_STILL_BANNERS);
    // One animation at a time, in the order above.
    let animated = tab_animated
        .or_else(|| personal_banner_animation_wanted(app, local))
        .or_else(|| picker_animation_wanted(app, local))
        .or_else(|| banner_animation_wanted(model, app, local));
    (still, animated)
}

/// The animation of the open picker's "Your banner" card (personal name banners client plan
/// Task 8): only while its picture is hovered and banners may animate
/// (`personal_banner::wanted`). It is what the user points at, so it comes after a hovered
/// Banners tab picture and before the sample rows' preview.
#[must_use]
pub fn personal_banner_animation_wanted(app: &App, local: &crate::app::Local) -> Option<Url> {
    let guild = picker_open(app, local)?;
    super::personal_banner::wanted(app, &local.media, guild).1
}

/// Asks for the hovered row's banner animation ([`banner_animation_wanted`]) through
/// `Images::request_restricted` (`RestrictedKind::NameplateAnimated`), after dropping the
/// animations asked for before and wanted no more (`Images::retain_animated_banners`): one
/// animation decoded at a time, and none once the pointer has left the row.
pub fn request_banner_animation(
    images: &mut Images,
    animation: Option<&Url>,
) -> iced::Task<crate::images::Message> {
    images.retain_animated_banners(animation);
    match animation {
        Some(url) => {
            images.request_restricted(url, crate::images::RestrictedKind::NameplateAnimated)
        }
        None => iced::Task::none(),
    }
}

/// The window's scale factor in physical pixels per logical one: the monitor's (1 until iced
/// has said) times the zoom (`app::scale_factor`). What banners are decoded for (spec §7: at
/// 1 the 320 px wide picture, above it the 640 px one).
#[must_use]
pub fn banner_scale(app: &App, state: &State) -> f32 {
    let monitor = state
        .monitor_scale
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or(1.0);
    monitor * crate::app::scale_factor(app)
}

/// The still banners of the member list's rows near its viewport (member cosmetics plan,
/// Task 26), at the size [`banner_scale`] decodes them at: the shell asks for each through
/// `Images::request_restricted` (`RestrictedKind::NameplateStill`), which fetches from the
/// accounts' media hosts only. The rows on screen come first, then the others outward from
/// its middle; at most [`MAX_STILL_BANNERS`] distinct pictures. While the cosmetics picker
/// shows, its banners come first (`cosmetics_picker::wanted_banners`). Empty while the
/// account's server has no member cosmetics (no row carries any).
#[must_use]
pub fn banners_wanted(model: &MainModel, app: &App, local: &crate::app::Local) -> Vec<Url> {
    let scale = banner_scale(app, &local.media);
    // The cosmetics picker's first while it shows (member cosmetics plan Task 30): the banner
    // its sample rows show, then its tiles near its scroll area. The cap holds for both; the
    // sheet leaves the member list behind it [`MEMBER_LIST_BANNERS`] (review of PR #1490),
    // Settings hides the list.
    let mut urls: Vec<Url> = match picker_open(app, local) {
        Some(Some(guild)) => super::cosmetics_picker::wanted_banners(
            app,
            &local.account.community_profile.picker,
            Some(guild),
            scale,
            MAX_STILL_BANNERS - MEMBER_LIST_BANNERS,
        ),
        Some(None) => super::cosmetics_picker::wanted_banners(
            app,
            &local.settings.profile.name_style,
            None,
            scale,
            MAX_STILL_BANNERS,
        ),
        None => Vec::new(),
    };
    for member in near_viewport_by_distance(model, local) {
        let Some(banner) = member
            .cosmetics
            .as_ref()
            .and_then(|cosmetics| cosmetics.banner.as_ref())
        else {
            continue;
        };
        let url = banner.still_at(scale);
        if urls.contains(url) {
            continue;
        }
        if urls.len() == MAX_STILL_BANNERS {
            break;
        }
        urls.push(url.clone());
    }
    urls
}

/// The game pictures the screen shows (game icons spec §7.2, client plan Tasks 6 and 7; the
/// covers of #1523; the Activity section of §7.8): the member list's Activity cards near its
/// viewport ([`near_cards`]) whose game has a slot, in the section's order, then the "Playing" card's of the
/// open profile popout and modal; each URL once. Per slot, the cover when the activity has
/// one, and the icon only without a cover or once the cover failed or was refused
/// (`GameIconSlot::wanted`, from `local`'s images). Empty while the server has no game icons
/// (no block or card carries a slot then). [`game_pictures_wanted`] gives each its kind.
#[must_use]
pub fn game_icons_wanted(model: &MainModel, app: &App, local: &crate::app::Local) -> Vec<Url> {
    game_pictures_wanted(model, app, local)
        .into_iter()
        .map(|(url, _)| url)
        .collect()
}

/// [`game_icons_wanted`], each URL with the kind it is loaded as (`GameCover` for a cover,
/// `GameIcon` for an icon). The shell asks for them through [`request_game_pictures`].
#[must_use]
pub fn game_pictures_wanted(
    model: &MainModel,
    app: &App,
    local: &crate::app::Local,
) -> Vec<(Url, crate::images::RestrictedKind)> {
    let images = &local.media.images;
    let mut urls: Vec<(Url, crate::images::RestrictedKind)> = Vec::new();
    let mut add = |slot: &crate::widgets::game_icon::GameIconSlot, size: GameIconSize| {
        for (url, kind) in slot.wanted_kinds_at(size, |url| images.state(url)) {
            if !urls.iter().any(|(known, _)| known == url) {
                urls.push((url.clone(), kind));
            }
        }
    };
    for member in near_cards(model, local) {
        if let Some(slot) = member.game.as_ref().and_then(|game| game.icon.as_ref()) {
            add(slot, GameIconSize::Activity);
        }
    }
    // The sidebar's voice rows whose game tiles are near its viewport (§7.9), the icon first.
    for slot in voice_game_slots(app, local) {
        add(&slot, GameIconSize::VoiceRow);
    }
    // The "Playing" card of the open profile popout and modal (client plan Task 7).
    let open = app
        .profiles
        .open
        .map(|open| open.key.user_id)
        .into_iter()
        .chain(app.profiles.modal.map(|modal| modal.user_id));
    for user_id in open {
        if let Some(slot) =
            super::profile_popout::activity_card(app, user_id).and_then(|card| card.icon)
        {
            add(&slot, GameIconSize::Card);
        }
    }
    urls
}

/// The slots of the sidebar's voice rows whose game tiles are in or near its viewport, as
/// their sensors last said (`voice_participants::State::games_in_view`), in that set's order:
/// only rows still drawn (the channel in the open guild, its category expanded, the user in
/// it and playing on a server with game icons).
fn voice_game_slots(app: &App, local: &crate::app::Local) -> Vec<GameIconSlot> {
    let shown = |channel_id: Snowflake| {
        app.channels.by_id.get(&channel_id).is_some_and(|channel| {
            channel.guild_id.is_some()
                && channel.guild_id == app.ui.selected_guild
                && !channel.parent_id.is_some_and(|category| {
                    flaxative_core::notif_settings::is_collapsed(app, category)
                })
        })
    };
    local
        .sidebar
        .voice
        .games_in_view()
        .filter(|(channel_id, _)| shown(*channel_id))
        .filter(|(channel_id, user_id)| {
            flaxative_core::selectors::voice_channel_participants(app, *channel_id)
                .iter()
                .any(|row| row.user_id == *user_id)
        })
        .filter_map(|(_, user_id)| {
            let game = super::status_popout::activity(app, user_id)?;
            crate::widgets::game_icon::slot(app, game.icon.as_ref(), GameIconSize::VoiceRow)
        })
        .collect()
}

/// Asks for `icons` through `Images::request_restricted` as game icons
/// (`RestrictedKind::GameIcon`), which fetches from the accounts' media hosts only, caps the
/// body and checks the picture's header before decoding it. A URL asked for before is not
/// fetched again, a refused one never, a failed one once its retry is due.
pub fn request_game_icons(
    images: &mut Images,
    icons: &[Url],
) -> Vec<iced::Task<crate::images::Message>> {
    icons
        .iter()
        .map(|url| images.request_restricted(url, crate::images::RestrictedKind::GameIcon))
        .collect()
}

/// Asks for `pictures` ([`game_pictures_wanted`]) through `Images::request_restricted`, each
/// as its kind (a cover as `GameCover`, whose `404` is final; an icon as `GameIcon`).
pub fn request_game_pictures(
    images: &mut Images,
    pictures: &[(Url, crate::images::RestrictedKind)],
) -> Vec<iced::Task<crate::images::Message>> {
    pictures
        .iter()
        .map(|(url, kind)| images.request_restricted(url, *kind))
        .collect()
}

/// The member list rows within its viewport ± one screen
/// ([`member_list::visible_rows`](super::member_list::visible_rows)), from where the list's
/// scrollable last said it is (the first screen while it has not told).
/// The name fonts the member list's rows near its viewport wear and the font registry wants
/// (`LoadedFonts::want`, member cosmetics plan Task 29): each URL once, in list order, every
/// one of them (no per-run cap; [`fonts_to_request`] paces them). A font is fetched only once
/// a row that shows it is near the viewport.
#[must_use]
pub fn wanted_fonts(model: &MainModel, local: &crate::app::Local) -> Vec<RowFont> {
    let mut fonts: Vec<RowFont> = Vec::new();
    for member in near_viewport(model, local) {
        let Some(font) = member.cosmetics.as_ref().and_then(|c| c.font.as_ref()) else {
            continue;
        };
        if local.fonts.want(font) && !fonts.iter().any(|f| f.url == font.url) {
            fonts.push(font.clone());
        }
    }
    fonts
}

/// The names of the member list's rows near its viewport to check in their name fonts
/// (`LoadedFonts::wants_name`; hostile-server review, finding 2): each font and name once, in
/// list order, for fonts that are registered.
#[must_use]
pub fn wanted_names(model: &MainModel, local: &crate::app::Local) -> Vec<(RowFont, String)> {
    let mut names: Vec<(RowFont, String)> = Vec::new();
    for member in near_viewport(model, local) {
        let Some(font) = member.cosmetics.as_ref().and_then(|c| c.font.as_ref()) else {
            continue;
        };
        if local.fonts.wants_name(font, &member.name)
            && !names
                .iter()
                .any(|(f, name)| f.url == font.url && *name == member.name)
        {
            names.push((font.clone(), member.name.clone()));
        }
    }
    names
}

/// The user's own name in the fonts the open cosmetics picker lists, to check in each
/// (`cosmetics_picker::wanted_names`).
#[must_use]
pub fn picker_wanted_names(app: &App, local: &crate::app::Local) -> Vec<(RowFont, String)> {
    match picker_open(app, local) {
        Some(guild) => super::cosmetics_picker::wanted_names(app, guild, &local.fonts),
        None => Vec::new(),
    }
}

/// The fonts the cosmetics picker lists while it shows and the font registry wants (member
/// cosmetics plan Task 30), every one of them: fetched as the member list's are, through the
/// restricted loader. Those of the rows in view first (`cosmetics_picker::wanted_fonts`).
#[must_use]
pub fn picker_wanted_fonts(app: &App, local: &crate::app::Local) -> Vec<RowFont> {
    let (mut shown, rest) = picker_wanted_font_parts(app, local);
    shown.extend(rest);
    shown
}

/// [`picker_wanted_fonts`] in its two parts: the rows in view's, and the others'.
fn picker_wanted_font_parts(app: &App, local: &crate::app::Local) -> (Vec<RowFont>, Vec<RowFont>) {
    let Some(guild) = picker_open(app, local) else {
        return (Vec::new(), Vec::new());
    };
    let state = match guild {
        Some(_) => &local.account.community_profile.picker,
        None => &local.settings.profile.name_style,
    };
    super::cosmetics_picker::wanted_fonts(app, state, guild, &local.fonts)
}

/// The name fonts to ask the restricted loader for now (`Images::request_restricted`), at
/// most [`FONT_LOADS_IN_FLIGHT`] on their way at a time: the open picker's shown fonts (its
/// sample rows' and the rows in view), then the member list's rows near its viewport, then
/// every other font the picker lists, each URL once. A font whose load is on its way, or
/// whose failed load is not due again yet, is passed over (so one font that keeps failing
/// never holds the others back); once one arrives, the next frame asks for the next. With no
/// cap on how many (Charles, 2026-11-27), a list of any length ends up loaded whole, at the
/// loader's validation pace, the rows in view first.
#[must_use]
pub fn fonts_to_request(model: &MainModel, app: &App, local: &crate::app::Local) -> Vec<RowFont> {
    let images = &local.media.images;
    let on_their_way = local
        .fonts
        .asked_urls()
        .filter(|url| images.state(url) == crate::images::ImageState::Loading)
        .count();
    let room = FONT_LOADS_IN_FLIGHT.saturating_sub(on_their_way);
    let mut fonts: Vec<RowFont> = Vec::new();
    if room == 0 {
        return fonts;
    }
    let (shown, rest) = picker_wanted_font_parts(app, local);
    for font in shown
        .into_iter()
        .chain(wanted_fonts(model, local))
        .chain(rest)
    {
        if fonts.len() >= room {
            break;
        }
        if images.is_due(&font.url) && !fonts.iter().any(|f| f.url == font.url) {
            fonts.push(font);
        }
    }
    fonts
}

/// The animation the open cosmetics picker's sample rows play, without a hover (spec §5.8;
/// Charles, 2026-11-27): `cosmetics_picker::sample_animation_wanted` of the picker shown;
/// `None` while no picker shows.
#[must_use]
pub fn picker_animation_wanted(app: &App, local: &crate::app::Local) -> Option<Url> {
    let guild = picker_open(app, local)?;
    let state = match guild {
        Some(_) => &local.account.community_profile.picker,
        None => &local.settings.profile.name_style,
    };
    super::cosmetics_picker::sample_animation_wanted(super::cosmetics_picker::Context {
        app,
        guild,
        state,
        media: &local.media,
        fonts: None,
    })
}

/// Whether the cosmetics picker shows, and for which community: `Some(Some(guild))` for
/// "Edit community profile", `Some(None)` for Settings → Profile's "Name style" card.
#[must_use]
pub fn picker_open(app: &App, local: &crate::app::Local) -> Option<Option<Snowflake>> {
    if let Some(guild) =
        super::modals::community_profile::model(app, &local.account.community_profile)
    {
        return Some(Some(guild));
    }
    (app.ui.settings == Some(flaxative_core::SettingsTab::MyProfile)
        && super::cosmetics_picker::available(app))
    .then_some(None)
}

/// How the member list the screen shows is laid out (a community's when there is none).
fn members_kind(model: &MainModel) -> super::member_list::ListKind {
    model.members.as_ref().map_or(
        super::member_list::ListKind::Community,
        super::model::Members::kind,
    )
}

/// [`near_viewport`]'s rows, the one in the viewport's middle first, then outward.
fn near_viewport_by_distance<'a>(
    model: &'a MainModel,
    local: &crate::app::Local,
) -> Vec<&'a super::model::MemberModel> {
    let viewport = local.member_list.viewport();
    let expanded = local.member_list.expansion();
    let mut rows: Vec<(u64, &super::model::MemberModel)> = match &model.members {
        None => return Vec::new(),
        Some(super::model::Members::Community(list)) => {
            let metrics = list.metrics(expanded);
            let near = metrics.near(viewport);
            let (first, last) = metrics.visible(viewport);
            let middle = first.midpoint(last);
            let mut rows: Vec<_> = list
                .members()
                .filter(|(row, _)| near.contains(row))
                .collect();
            rows.sort_by_key(|(row, _)| row.abs_diff(middle));
            return rows.into_iter().map(|(_, member)| member).collect();
        }
        Some(super::model::Members::GroupDm(groups)) => {
            let kind = super::member_list::ListKind::GroupDm;
            let range = super::member_list::visible_rows(groups, kind, viewport, expanded);
            let height = if viewport.height.is_finite() {
                viewport.height.max(0.0)
            } else {
                0.0
            };
            let middle = super::member_list::visible_rows(
                groups,
                kind,
                super::member_list::MemberViewport {
                    offset_y: viewport.offset_y + height / 2.0,
                    height: 0.0,
                },
                expanded,
            )
            .start as u64;
            let rows = groups
                .iter()
                .flat_map(|group| &group.members)
                .enumerate()
                .skip(range.start)
                .take(range.len())
                .map(|(index, member)| (index as u64, member))
                .collect::<Vec<_>>();
            rows.into_iter()
                .map(|(index, member)| (index.abs_diff(middle), member))
                .collect()
        }
    };
    rows.sort_by_key(|(distance, _)| *distance);
    rows.into_iter().map(|(_, member)| member).collect()
}

/// The member list rows within its viewport ± one screen, in list order: a community's
/// built rows that [`Metrics::near`](super::member_list::layout::Metrics::near) finds (the
/// model holds no others), a group DM's that
/// [`member_list::visible_rows`](super::member_list::visible_rows) finds. Placeholders ask
/// for nothing.
fn near_viewport<'a>(
    model: &'a MainModel,
    local: &crate::app::Local,
) -> Vec<&'a super::model::MemberModel> {
    let viewport = local.member_list.viewport();
    let expansion = local.member_list.expansion();
    match &model.members {
        None => Vec::new(),
        Some(super::model::Members::Community(list)) => {
            let near = list.metrics(expansion).near(viewport);
            list.members()
                .filter(|(row, _)| near.contains(row))
                .map(|(_, member)| member)
                .collect()
        }
        Some(super::model::Members::GroupDm(groups)) => {
            let range = super::member_list::visible_rows(
                groups,
                super::member_list::ListKind::GroupDm,
                viewport,
                expansion,
            );
            groups
                .iter()
                .flat_map(|group| &group.members)
                .skip(range.start)
                .take(range.len())
                .collect()
        }
    }
}

/// The members whose cards the member list's Activity section draws within its viewport ± one
/// screen ([`member_list::visible_cards`](super::member_list::visible_cards)): the cards whose
/// pictures and avatars are asked for. A community's section draws on rows 0–99 (member list
/// ranges spec §5.5).
pub(crate) fn near_cards<'a>(
    model: &'a MainModel,
    local: &crate::app::Local,
) -> Vec<&'a super::model::MemberModel> {
    let viewport = local.member_list.viewport();
    let expansion = local.member_list.expansion();
    match &model.members {
        None => Vec::new(),
        Some(super::model::Members::Community(list)) => {
            super::member_list::near_player_cards(list, viewport, expansion)
        }
        Some(super::model::Members::GroupDm(groups)) => super::member_list::near_card_members(
            groups,
            super::member_list::ListKind::GroupDm,
            viewport,
            expansion,
        ),
    }
}

/// The Twemoji images of the Unicode emoji in the names the screen draws (#622): every
/// guild's, channel's, thread's and forum post's name, and every DM's (the other user's name
/// for a one-to-one DM), wherever it shows (the sidebar, the header, the thread panel, the
/// quick switcher, the inbox, search results). Few names have emoji, and the same few emoji
/// recur, so the set is small.
#[must_use]
pub fn name_emoji(app: &App) -> Vec<Url> {
    let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Vec::new();
    };
    let guilds = app
        .guilds
        .by_id
        .values()
        .map(|guild| std::borrow::Cow::Borrowed(guild.guild.name.as_str()));
    let channels = app
        .channels
        .by_id
        .values()
        .filter_map(|channel| match channel.guild_id {
            Some(_) => channel.name.as_deref().map(std::borrow::Cow::Borrowed),
            None => Some(std::borrow::Cow::Owned(
                flaxative_core::selectors::sidebar::dm_name(app, channel),
            )),
        });
    // Threads and forum posts are kept apart from the channels (`app.chat.threads`).
    let threads = app
        .chat
        .threads
        .by_id
        .values()
        .filter_map(|thread| thread.name.as_deref().map(std::borrow::Cow::Borrowed));
    // The voice regions' flags of the open channel settings (#777 item 4).
    let regions = app
        .admin
        .channel_settings
        .as_ref()
        .and_then(|settings| match &settings.regions {
            flaxative_core::admin::Loadable::Loaded(regions) => Some(regions.as_slice()),
            _ => None,
        })
        .unwrap_or_default()
        .iter()
        .map(|region| std::borrow::Cow::Borrowed(region.emoji.as_str()));
    let mut urls: Vec<Url> = guilds
        .chain(channels)
        .chain(threads)
        .chain(regions)
        .filter(|name| !name.is_ascii())
        .flat_map(|name| crate::widgets::emoji_text::wanted(&name, endpoints))
        .collect();
    urls.sort();
    urls.dedup();
    urls
}

/// What names draw their emoji from ([`crate::widgets::emoji_text`]): the loaded images
/// and the instance's endpoints; `None` before login (the names then show the glyphs).
#[must_use]
pub fn name_images<'a>(
    app: &'a App,
    state: &'a State,
) -> Option<crate::widgets::emoji::EmojiImages<'a>> {
    let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return None;
    };
    Some(crate::widgets::emoji::EmojiImages {
        images: &state.images,
        endpoints,
        elapsed: state.elapsed,
    })
}

/// The avatar of a user, in the guild when there is one (the member's own avatar wins).
/// `None` endpoints (not logged in) give the default avatar.
#[must_use]
pub fn user_avatar(app: &App, user_id: Snowflake, guild_id: Option<Snowflake>) -> Avatar {
    let default = Avatar::Default(flaxative_core::media_urls::default_avatar_index(user_id));
    let flaxative_core::Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return default;
    };
    let Some(user) = app.users.get(user_id) else {
        return default;
    };
    let member_hash = guild_id.and_then(|guild| {
        app.guilds
            .by_id
            .get(&guild)?
            .members
            .get(&user_id)?
            .avatar
            .clone()
    });
    match guild_id {
        Some(guild) => flaxative_core::member_avatar(
            endpoints,
            guild,
            user,
            member_hash.as_deref(),
            flaxative_core::media_urls::AVATAR_SIZE_DEFAULT,
        ),
        None => flaxative_core::user_avatar(
            endpoints,
            user,
            flaxative_core::media_urls::AVATAR_SIZE_DEFAULT,
        ),
    }
}

/// New string (cosmetics re-check, finding 3): the menus' toast, once a run, when the loader
/// holds back a member's name font because the client did not close properly twice in a row
/// while it was in use. Those names are drawn in the default font until a run ends cleanly.
pub const FONTS_HELD_BACK_NOTICE: &str = flaxative_core::product_text!("Some name fonts are off for now: ", " did not close properly the last two times it showed them.");

/// A member name font's load failed with `error`: the first one this run held back after
/// crashes puts up [`FONTS_HELD_BACK_NOTICE`] as the menus' toast. Returns whether it did.
pub fn font_refused(local: &mut crate::app::Local, error: &crate::images::ImageError) -> bool {
    if !local.fonts.first_held_back(error) {
        return false;
    }
    local.account.menus.show_toast(FONTS_HELD_BACK_NOTICE);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guild_corner_reverses_without_a_jump_and_respects_reduced_motion() {
        let mut state = State::default();
        let id = Snowflake(1);
        let target = Hovered::Guild(id);
        state.hover(target);
        state.transition_guild(None, false);
        state.elapsed = Duration::from_millis(35);
        let mid = state.guild_corner(id, true);
        assert!(mid > 0.5 && mid < 1.0);
        state.unhover(target);
        state.transition_guild(Some(target), false);
        assert!((state.guild_corner(id, false) - mid).abs() < 0.001);
        state.elapsed += Duration::from_millis(70);
        assert!(!state.guild_animating());
        state.hover(target);
        state.transition_guild(None, true);
        assert!(!state.guild_animating());
        assert!((state.guild_corner(id, true) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn only_hover_targets_that_change_media_wanted_require_invalidation() {
        for target in [
            Hovered::Guild(Snowflake(1)),
            Hovered::Message(Snowflake(2)),
            Hovered::Member(Snowflake(3)),
            Hovered::MemberRow(Snowflake(3)),
            Hovered::Dm(Snowflake(4)),
            Hovered::RailDm(Snowflake(4)),
            Hovered::UserArea,
            Hovered::Banner,
            Hovered::ProfileBanner,
            Hovered::Nameplate(Snowflake(5)),
            Hovered::PersonalBanner,
        ] {
            assert!(hover_changes_wanted(target), "{target:?}");
        }
        assert!(!hover_changes_wanted(Hovered::ActivityCard(Snowflake(6))));
        assert!(!hover_changes_wanted(Hovered::VoiceChannel(Snowflake(7))));
        assert!(hover_transition_changes_wanted(
            Some(Hovered::Guild(Snowflake(1))),
            Hovered::ActivityCard(Snowflake(6)),
        ));
        assert!(!hover_transition_changes_wanted(
            Some(Hovered::ActivityCard(Snowflake(6))),
            Hovered::VoiceChannel(Snowflake(7)),
        ));
    }

    #[test]
    fn local_pointer_motion_skips_scans_but_release_and_media_transitions_do_not() {
        use super::super::{Message, media_viewer, messages, threads};
        use crate::widgets::{rich_text, text_selection};

        let drag = messages::Message::RichText {
            message: Snowflake(1),
            event: rich_text::Message::Select(text_selection::Event::Drag(
                text_selection::TextPos::new(0, 3),
            )),
        };
        let scan = |event| requires_scan(None, &event);
        assert!(!scan(Message::Messages(drag.clone())));
        let panel = threads::panel::Message::Chat(drag);
        assert!(!scan(Message::Threads(threads::Message::Panel(panel))));
        let moved = media_viewer::Message::DragTo(iced::Point::ORIGIN);
        assert!(!scan(Message::MediaViewer(moved)));
        assert!(scan(Message::MediaViewer(media_viewer::Message::DragEnd)));
        assert!(scan(Message::Messages(messages::Message::VisibleRows(Vec::new()))));
        assert!(requires_scan(
            Some(Hovered::Message(Snowflake(1))),
            &Message::Hover(Hovered::ActivityCard(Snowflake(2))),
        ));
    }

    #[test]
    fn hover_exit_after_the_next_entry_is_ignored() {
        let mut state = State::default();
        state.hover(Hovered::Guild(Snowflake(1)));
        state.hover(Hovered::Guild(Snowflake(2)));
        state.unhover(Hovered::Guild(Snowflake(1)));
        assert!(state.is_hovered(Hovered::Guild(Snowflake(2))));
        state.unhover(Hovered::Guild(Snowflake(2)));
        assert_eq!(state.hovered, None);
    }

    #[test]
    fn a_hovered_animation_starts_with_the_hover() {
        let mut state = State {
            elapsed: Duration::from_secs(10),
            ..State::default()
        };
        state.hover(Hovered::UserArea);
        state.elapsed = Duration::from_millis(10_300);
        assert_eq!(state.clock(true), Duration::from_millis(300));
        assert_eq!(state.clock(false), Duration::from_millis(10_300));
    }
}
