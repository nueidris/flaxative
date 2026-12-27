//! The common native wheel policy. Ordinary scrollables and the virtual chat list
//! share this distance-based controller; neither has a target tied to a layout.
use crate::core::time::{Duration, Instant};
use crate::core::{Vector, mouse};
use std::cell::Cell;

const WHEEL_LINE: f32 = 60.0;
const GLIDE_TIME: Duration = Duration::from_millis(180);
const GLIDE_FIRST_FRAME: Duration = Duration::from_micros(16_667);
const MAX_FRAME: Duration = Duration::from_millis(32);

thread_local! {
    static SMOOTH_WHEEL: Cell<bool> = const { Cell::new(true) };
}

/// Set once before building a native app view. Widgets capture the current policy
/// at construction, so a subsequent rebuild also respects an accessibility change.
pub fn set_smooth_wheel(enabled: bool) {
    SMOOTH_WHEEL.set(enabled);
}

/// Whether discrete wheel events should glide in the current view.
pub fn smooth_wheel() -> bool {
    SMOOTH_WHEEL.get()
}

/// Converts the event to logical pixels and identifies a discrete wheel notch.
/// Iced only exposes units, not the input device. Fine and diagonal pixel events
/// are kept direct; common whole-pixel detents follow the same policy as lines.
pub fn motion(delta: mouse::ScrollDelta, shift: bool) -> (Vector, bool) {
    match delta {
        mouse::ScrollDelta::Lines { x, y } => {
            let (x, y) = if cfg!(target_os = "macos") && shift {
                (y, x)
            } else {
                (x, y)
            };
            let vector = if shift {
                Vector::new(y, x)
            } else {
                Vector::new(x, y)
            };
            (-vector * WHEEL_LINE, true)
        }
        mouse::ScrollDelta::Pixels { x, y } => {
            let notch =
                |n: f32| matches!(n.abs(), 40.0 | 60.0 | 80.0 | 100.0 | 120.0);
            (
                -Vector::new(x, y),
                (x == 0.0 && notch(y)) || (y == 0.0 && notch(x)),
            )
        }
    }
}

/// Whether an axis can use another wheel event. At an edge only a reversal of
/// an existing glide belongs here; otherwise a parent may consume the event.
pub fn can_scroll(delta: f32, offset: f32, extent: f32, glide: &Glide) -> bool {
    delta.is_finite()
        && delta != 0.0
        && extent > 0.0
        && ((delta < 0.0 && offset > 0.0)
            || (delta > 0.0 && offset < extent)
            || glide.is_active() && delta.signum() != glide.pending().signum())
}

/// What wheel notches still have to move the list, spread over the frames after them.
///
/// It is a distance, not a target offset: rows added above or measured meanwhile move the
/// offset, and the glide goes on from there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glide {
    /// Pixels left to go, down when positive.
    left: f32,
    remaining: Duration,
    /// The last frame it moved in; `None` before its first.
    frame: Option<Instant>,
}

impl Glide {
    /// Adds `down` pixels to go; a notch the other way takes from what is left.
    pub fn push(&mut self, down: f32) {
        if down.is_finite() && down != 0.0 {
            self.left += down;
            self.remaining = GLIDE_TIME;
            if self.left == 0.0 {
                *self = Self::default();
            }
        }
    }

    /// The unspent distance, for a policy change or cancellation.
    pub fn pending(&self) -> f32 {
        self.left
    }

    /// Whether it has something left to go.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.left != 0.0
    }

    /// How far to move for the frame at `now`: the same distance over the same time at any
    /// frame rate, and nothing when asked again for the same frame.
    pub fn step(&mut self, now: Instant) -> f32 {
        if !self.is_active() {
            return 0.0;
        }
        let elapsed = self.frame.map_or(GLIDE_FIRST_FRAME, |frame| {
            now.saturating_duration_since(frame).min(MAX_FRAME)
        });
        if elapsed.is_zero() {
            return 0.0;
        }
        if elapsed >= self.remaining {
            return std::mem::take(self).left;
        }
        // Quadratic ease-out, expressed as a fraction of the remaining distance.
        // Rebase each step on the laid-out anchor, even after a history prepend.
        let t = elapsed.as_secs_f32() / self.remaining.as_secs_f32();
        let step = self.left * t * (2.0 - t);
        self.left -= step;
        self.remaining -= elapsed;
        self.frame = Some(now);
        step
    }
}
