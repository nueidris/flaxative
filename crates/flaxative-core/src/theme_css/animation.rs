//! Keyframe animations: how a theme writes one, and what a part looks like on the way.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use super::style::{Easing, Style, easing, longhands};
use super::syntax::{Component, split_commas, split_spaces};
use super::value::{Reject, Units, keyword, number, time};

/// Which way the keyframes are played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

/// The `animation` properties of one element.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub name: Option<String>,
    pub duration_ms: f32,
    pub delay_ms: f32,
    pub easing: Easing,
    /// How often it plays; infinite for one that never ends.
    pub iterations: f32,
    pub playback: Playback,
    /// Whether the first keyframe already shows during the delay.
    pub fills_before: bool,
    /// Whether the last keyframe stays once it has played.
    pub fills_after: bool,
    pub paused: bool,
}

impl Animation {
    pub const NONE: Self = Self {
        name: None,
        duration_ms: 0.0,
        delay_ms: 0.0,
        easing: Easing::Ease,
        iterations: 1.0,
        playback: Playback::Normal,
        fills_before: false,
        fills_after: false,
        paused: false,
    };

    /// Reads the shorthand.
    pub fn read(value: &[Component], units: &Units) -> Result<Self, Reject> {
        let mut animation = Self::NONE;
        let mut times = Vec::new();
        for word in split_spaces(single(value)?) {
            if let Ok(time) = time(word, units) {
                times.push(time);
            } else if let Some(easing) = easing(word) {
                animation.easing = easing?;
            } else if let Ok(count) = iterations(word, units) {
                animation.iterations = count;
            } else if let Ok(playback) = playback(word) {
                animation.playback = playback;
            } else if let Ok(paused) = paused(word) {
                animation.paused = paused;
            } else if keyword(word).as_deref() != Some("none")
                && let Ok(fills) = fills(word)
            {
                (animation.fills_before, animation.fills_after) = fills;
            } else if animation.name.is_none() {
                animation.name = name(word)?;
            } else {
                return Err(Reject::Invalid);
            }
        }
        (animation.duration_ms, animation.delay_ms) = match times[..] {
            [] => (0.0, 0.0),
            [duration] if duration >= 0.0 => (duration, 0.0),
            [duration, delay] if duration >= 0.0 => (duration, delay),
            _ => return Err(Reject::Invalid),
        };
        Ok(animation)
    }

    /// Sets one longhand, named without its `animation-`.
    pub fn set(&mut self, part: &str, value: &[Component], units: &Units) -> Result<(), Reject> {
        let value = single(value)?;
        match part {
            "name" => self.name = name(value)?,
            "duration" => match time(value, units)? {
                duration if duration >= 0.0 => self.duration_ms = duration,
                _ => return Err(Reject::Invalid),
            },
            "delay" => self.delay_ms = time(value, units)?,
            "timing-function" => self.easing = easing(value).unwrap_or(Err(Reject::Invalid))?,
            "iteration-count" => self.iterations = iterations(value, units)?,
            "direction" => self.playback = playback(value)?,
            "fill-mode" => (self.fills_before, self.fills_after) = fills(value)?,
            "play-state" => self.paused = paused(value)?,
            _ => return Err(Reject::Unsupported("this property")),
        }
        Ok(())
    }

    /// Where between the first and the last keyframe the animation is, from 0 to 1. `None`
    /// before and after it, unless it fills that time.
    fn progress(&self, elapsed: Duration) -> Option<f32> {
        let duration = f64::from(self.duration_ms);
        let iterations = f64::from(self.iterations);
        let elapsed = if self.paused {
            0.0
        } else {
            elapsed.as_secs_f64() * 1000.0
        };
        let active = elapsed - f64::from(self.delay_ms);
        let played = if active < 0.0 {
            self.fills_before.then_some(0.0)?
        } else if duration > 0.0 {
            active / duration
        } else {
            iterations
        };
        let (iteration, at) = if played < iterations {
            (played.floor(), played.fract())
        } else {
            self.fills_after.then_some(())?;
            // The end of the last round, not the start of one more.
            match iterations {
                whole if whole.is_infinite() || whole == 0.0 => (0.0, 0.0),
                whole if whole.fract() == 0.0 => (whole - 1.0, 1.0),
                part => (part.floor(), part.fract()),
            }
        };
        let odd = iteration % 2.0 == 1.0;
        let back = match self.playback {
            Playback::Normal => false,
            Playback::Reverse => true,
            Playback::Alternate => odd,
            Playback::AlternateReverse => !odd,
        };
        #[expect(clippy::cast_possible_truncation, reason = "a share from 0 to 1")]
        let at = at as f32;
        Some(if back { 1.0 - at } else { at })
    }

    /// Whether the look still changes later than `elapsed`.
    #[must_use]
    pub fn runs(&self, elapsed: Duration) -> bool {
        let length = f64::from(self.duration_ms) * f64::from(self.iterations);
        !self.paused
            && self.duration_ms > 0.0
            && self.iterations > 0.0
            && elapsed.as_secs_f64() * 1000.0 < f64::from(self.delay_ms) + length
    }
}

/// One of the `@keyframes`, computed for an element.
#[derive(Debug, Clone)]
pub struct Frame {
    pub offset: f32,
    /// How it moves on to the next one, when it says so itself.
    pub easing: Option<Easing>,
    /// The element as this keyframe makes it.
    pub style: Arc<Style>,
    /// The properties the keyframe sets.
    pub names: Vec<String>,
}

/// The way one property goes.
#[derive(Debug, Clone, PartialEq)]
struct Track {
    property: String,
    /// In the order of their offsets, the first at 0 and the last at 1.
    stops: Vec<(f32, Easing, Arc<Style>)>,
}

/// An animation with the keyframes it plays on one element.
#[derive(Debug, Clone, PartialEq)]
pub struct Motion {
    pub animation: Animation,
    tracks: Vec<Track>,
}

impl Motion {
    /// `None` when the keyframes, sorted by their offsets, set nothing. `base` stands in for
    /// a first or last keyframe that leaves a property out.
    pub fn new(animation: Animation, base: &Arc<Style>, frames: &[Frame]) -> Option<Self> {
        let names = frames.iter().flat_map(|frame| &frame.names);
        let properties: BTreeSet<String> = names.flat_map(|name| longhands(name)).collect();
        let tracks: Vec<_> = properties
            .into_iter()
            .map(|property| {
                let mut stops: Vec<(f32, Easing, Arc<Style>)> = Vec::new();
                for frame in frames {
                    if !frame
                        .names
                        .iter()
                        .any(|name| longhands(name).contains(&property))
                    {
                        continue;
                    }
                    stops.pop_if(|(offset, ..)| *offset >= frame.offset);
                    let easing = frame.easing.unwrap_or(animation.easing);
                    stops.push((frame.offset, easing, Arc::clone(&frame.style)));
                }
                if stops.first().is_none_or(|(offset, ..)| *offset > 0.0) {
                    stops.insert(0, (0.0, animation.easing, Arc::clone(base)));
                }
                if stops.last().is_none_or(|(offset, ..)| *offset < 1.0) {
                    stops.push((1.0, animation.easing, Arc::clone(base)));
                }
                Track { property, stops }
            })
            .collect();
        (!tracks.is_empty()).then_some(Self { animation, tracks })
    }

    /// The properties that move, shorthands split up.
    pub fn properties(&self) -> impl Iterator<Item = &str> {
        self.tracks.iter().map(|track| track.property.as_str())
    }

    /// The look `elapsed` after the start, or `None` while the element looks as without the
    /// animation.
    #[must_use]
    pub fn at(&self, base: &Style, elapsed: Duration) -> Option<Style> {
        let progress = self.animation.progress(elapsed)?;
        let mut style = base.clone();
        for Track { property, stops } in &self.tracks {
            let next = stops.partition_point(|(offset, ..)| *offset <= progress);
            let next = next.clamp(1, stops.len() - 1);
            let (start, easing, from) = &stops[next - 1];
            let (end, _, to) = &stops[next];
            let along = easing.at((progress - start) / (end - start));
            style.mix(property, from, to, along);
        }
        Some(style)
    }
}

/// The value itself, when it names one animation and not several.
fn single(value: &[Component]) -> Result<&[Component], Reject> {
    match split_commas(value).count() {
        1 if !value.is_empty() => Ok(value),
        0 | 1 => Err(Reject::Invalid),
        _ => Err(Reject::Unsupported("several animations")),
    }
}

fn name(value: &[Component]) -> Result<Option<String>, Reject> {
    match value {
        [Component::Ident(name)] if name.eq_ignore_ascii_case("none") => Ok(None),
        [Component::Ident(name) | Component::Str(name)] => Ok(Some(name.clone())),
        _ => Err(Reject::Invalid),
    }
}

fn iterations(value: &[Component], units: &Units) -> Result<f32, Reject> {
    match keyword(value).as_deref() {
        Some("infinite") => Ok(f32::INFINITY),
        _ => match number(value, units)? {
            count if count >= 0.0 => Ok(count),
            _ => Err(Reject::Invalid),
        },
    }
}

fn playback(value: &[Component]) -> Result<Playback, Reject> {
    match keyword(value).as_deref() {
        Some("normal") => Ok(Playback::Normal),
        Some("reverse") => Ok(Playback::Reverse),
        Some("alternate") => Ok(Playback::Alternate),
        Some("alternate-reverse") => Ok(Playback::AlternateReverse),
        _ => Err(Reject::Invalid),
    }
}

/// Whether the keyframes show before and after the animation.
fn fills(value: &[Component]) -> Result<(bool, bool), Reject> {
    match keyword(value).as_deref() {
        Some("none") => Ok((false, false)),
        Some("backwards") => Ok((true, false)),
        Some("forwards") => Ok((false, true)),
        Some("both") => Ok((true, true)),
        _ => Err(Reject::Invalid),
    }
}

fn paused(value: &[Component]) -> Result<bool, Reject> {
    match keyword(value).as_deref() {
        Some("running") => Ok(false),
        Some("paused") => Ok(true),
        _ => Err(Reject::Invalid),
    }
}

#[cfg(test)]
mod tests {
    use super::super::syntax::components;
    use super::*;

    fn read(css: &str) -> Result<Animation, Reject> {
        Animation::read(&components(css).unwrap(), &Units::default())
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn the_shorthand_takes_its_words_in_any_order() {
        let animation = read("infinite Pulse 2s alternate ease-in-out .5s both").unwrap();
        assert_eq!(
            animation,
            Animation {
                name: Some("Pulse".to_owned()),
                duration_ms: 2000.0,
                delay_ms: 500.0,
                easing: Easing::EaseInOut,
                iterations: f32::INFINITY,
                playback: Playback::Alternate,
                fills_before: true,
                fills_after: true,
                paused: false,
            }
        );
        assert_eq!(read("none"), Ok(Animation::NONE));
        assert_eq!(read("one two 1s"), Err(Reject::Invalid));
        assert_eq!(read("one -1s"), Err(Reject::Invalid));
        let several = Err(Reject::Unsupported("several animations"));
        assert_eq!(read("one 1s, two 1s"), several);
    }

    #[test]
    fn an_animation_plays_as_often_and_in_the_direction_it_says() {
        let near = |animation: &Animation, at: u64, wanted: Option<f32>| {
            let progress = animation.progress(ms(at));
            let same = match (progress, wanted) {
                (Some(progress), Some(wanted)) => (progress - wanted).abs() < 1e-4,
                (progress, wanted) => progress == wanted,
            };
            assert!(same, "{progress:?} instead of {wanted:?} after {at} ms");
        };
        let twice = read("a 100ms 50ms 2 alternate").unwrap();
        near(&twice, 0, None);
        near(&twice, 75, Some(0.25));
        near(&twice, 175, Some(0.75));
        near(&twice, 250, None);
        assert!(twice.runs(ms(249)) && !twice.runs(ms(250)));

        let kept = read("a 100ms 50ms 2 alternate both").unwrap();
        near(&kept, 0, Some(0.0));
        near(&kept, 900, Some(0.0));
        near(&read("a 100ms 1.5 forwards").unwrap(), 900, Some(0.5));
        near(&read("a 100ms forwards").unwrap(), 900, Some(1.0));
        near(&read("a 0s forwards").unwrap(), 0, Some(1.0));

        let endless = read("a 100ms infinite reverse").unwrap();
        near(&endless, 100_025, Some(0.75));
        assert!(endless.runs(ms(100_000_000)));
        let paused = read("a 100ms infinite paused -25ms").unwrap();
        near(&paused, 60, Some(0.25));
        assert!(!paused.runs(ms(0)));
    }
}
