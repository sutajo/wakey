//! A number wheel (hours or minutes), iOS style, as `wheel.slint`: drag,
//! flick with momentum, snap to a row, wrap around. Five rows visible, the
//! middle one is the value; the page draws the selection band behind it.
//!
//! The wheel's motion is [`WheelState`], kept in the page's state: touches
//! move it (through [`wheel`]'s [`Pointer`]), and while it moves the page
//! calls [`WheelState::tick`] every [`TICK`] (Slint's 16 ms `Timer`): after
//! release the velocity decays (friction), then a spring pulls the nearest
//! row into the middle. Every row that passes the middle is a tick (the
//! click sound) and becomes the value; [`Step::edited`] says the wheel
//! settled on another value.

use crate::color::Color;
use crate::font::INTER_72;
use crate::pointer::{Gesture, Pointer};
use crate::theme::{TEXT, TEXT_DIM};
use buoyant::view::prelude::*;
use core::time::Duration;

/// Row height; the page puts its selection band on the middle row.
pub const ROW_H: u32 = 96;
/// The wheel's size: 170 × five rows.
pub const WIDTH: u32 = 170;
pub const HEIGHT: u32 = 5 * ROW_H;
/// The physics step while the wheel moves.
pub const TICK: Duration = Duration::from_millis(16);

/// The wheel's motion, as `wheel.slint`'s properties.
#[derive(Clone, Debug, PartialEq)]
pub struct WheelState {
    /// Number of values: 24 or 60.
    count: i32,
    /// The value: the row in the middle, also while the wheel moves.
    value: i32,
    /// Continuous position in rows: `value` when at rest.
    pos: f32,
    /// Rows per tick.
    vel: f32,
    dragging: bool,
    moving: bool,
    /// The value changed since `edited` last reported.
    unreported: bool,
    press_pos: f32,
    press_y: i32,
    last_t: Duration,
}

/// What a touch or a tick did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// Rows that passed the middle (one click each).
    pub ticked: u32,
    /// The wheel settled on this value, another than before.
    pub edited: Option<i32>,
}

impl WheelState {
    /// A wheel of `count` values (24 or 60) at `value`.
    pub fn new(count: i32, value: i32) -> Self {
        Self {
            count,
            value,
            pos: value as f32,
            vel: 0.0,
            dragging: false,
            moving: false,
            unreported: false,
            press_pos: 0.0,
            press_y: 0,
            last_t: Duration::ZERO,
        }
    }

    pub fn value(&self) -> i32 {
        self.value
    }

    /// True while [`tick`](Self::tick) has work: the page runs its timer.
    pub fn moving(&self) -> bool {
        self.moving
    }

    fn wrap(&self, n: i32) -> i32 {
        n.rem_euclid(self.count)
    }

    /// The row in the middle right now.
    fn current(&self) -> i32 {
        self.wrap(self.pos.round() as i32)
    }

    /// Moves to `pos`; a new row in the middle is a tick and the value.
    fn set_pos(&mut self, pos: f32, step: &mut Step) {
        let before = self.current();
        self.pos = pos;
        let now = self.current();
        if now != before {
            self.value = now;
            self.unreported = true;
            step.ticked += 1;
        }
    }

    /// A touch on the wheel (local y), at app time `now`.
    pub fn gesture(&mut self, g: Gesture, now: Duration) -> Step {
        let mut step = Step::default();
        match g {
            Gesture::Down(p) => {
                self.dragging = true;
                self.moving = false;
                self.press_pos = self.pos;
                self.press_y = p.y;
                self.vel = 0.0;
                self.last_t = now;
            }
            Gesture::Move(p) => {
                let new = self.press_pos - (p.y - self.press_y) as f32 / ROW_H as f32;
                let dt = now.saturating_sub(self.last_t).as_secs_f32() / TICK.as_secs_f32();
                if dt > 0.0 {
                    self.vel = 0.5 * self.vel + 0.5 * (new - self.pos) / dt;
                    self.last_t = now;
                }
                self.set_pos(new, &mut step);
            }
            Gesture::Up(_) | Gesture::Cancel => {
                self.dragging = false;
                // A flick slower than this just snaps.
                if now.saturating_sub(self.last_t) > Duration::from_millis(80) {
                    self.vel = 0.0;
                }
                self.moving = true;
            }
        }
        step
    }

    /// One physics step (every [`TICK`] while [`moving`](Self::moving)).
    pub fn tick(&mut self) -> Step {
        let mut step = Step::default();
        if !self.moving {
            return step;
        }
        if self.vel.abs() > 0.03 {
            // At most 1.5 rows per tick.
            self.vel = self.vel.clamp(-1.5, 1.5) * 0.94;
            self.set_pos(self.pos + self.vel, &mut step);
        } else {
            let target = self.pos.round();
            let d = target - self.pos;
            if d.abs() < 0.02 {
                self.vel = 0.0;
                self.moving = false;
                let v = self.wrap(target as i32);
                self.set_pos(v as f32, &mut step);
                self.value = v;
                if self.unreported {
                    self.unreported = false;
                    step.edited = Some(v);
                }
            } else {
                self.vel = 0.0;
                self.set_pos(self.pos + d * 0.35, &mut step);
            }
        }
        step
    }
}

/// The wheel at `state`: seven rows of two digits at 72 px, the middle one
/// bright, the others fading with distance, clipped to five rows. Touches
/// go to `on` (which calls [`WheelState::gesture`]).
pub fn wheel<S, F>(state: &WheelState, on: F) -> impl View<Color, S> + use<S, F>
where
    F: Fn(&mut S, Gesture),
{
    let base = state.pos.floor();
    let frac = state.pos - base;
    let base = base as i32;
    let count = state.count;
    let rows: [(String, i32, Color); 7] = core::array::from_fn(|k| {
        let d = k as f32 - 3.0 - frac;
        let n = (base + k as i32 - 3).rem_euclid(count);
        let y = (2.0 * ROW_H as f32 + d * ROW_H as f32).round() as i32;
        let color = if d.abs() < 0.5 {
            TEXT
        } else {
            let a = (1.0 - d.abs() * 0.3).max(0.0);
            TEXT_DIM.with_alpha((a * 255.0).round() as u8)
        };
        (format!("{n:02}"), y, color)
    });
    Pointer::new(on, move |_held| {
        let row = |i: usize| {
            let (text, y, color) = rows[i].clone();
            Text::new(text, &INTER_72)
                .foreground_color(color)
                .frame_sized(WIDTH, ROW_H)
                .offset(0, y)
        };
        ZStack::new((row(0), row(1), row(2), row(3), row(4), row(5), row(6)))
            .with_alignment(Alignment::TopLeading)
            .frame_sized(WIDTH, HEIGHT)
            .with_alignment(Alignment::TopLeading)
            .clipped()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use buoyant::primitives::Point;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    /// Ticks until the wheel rests; the steps' sum.
    fn settle(w: &mut WheelState) -> Step {
        let mut all = Step::default();
        for _ in 0..1000 {
            if !w.moving() {
                break;
            }
            let s = w.tick();
            all.ticked += s.ticked;
            all.edited = s.edited.or(all.edited);
        }
        assert!(!w.moving(), "still moving");
        all
    }

    #[test]
    fn a_slow_drag_moves_row_by_row_and_snaps() {
        let mut w = WheelState::new(60, 30);
        w.gesture(Gesture::Down(Point::new(80, 240)), ms(0));
        // Two rows up, slowly.
        let mut ticks = 0;
        for i in 1..=20 {
            ticks += w
                .gesture(
                    Gesture::Move(Point::new(80, 240 - i * 10)),
                    ms(i as u64 * 50),
                )
                .ticked;
        }
        assert_eq!(ticks, 2);
        assert_eq!(w.value(), 32);
        // Released after a pause: no flick, it snaps to 32.
        w.gesture(Gesture::Up(Point::new(80, 40)), ms(1200));
        let s = settle(&mut w);
        assert_eq!(s.edited, Some(32));
        assert_eq!(w.value(), 32);
    }

    #[test]
    fn a_flick_carries_on_and_wraps() {
        let mut w = WheelState::new(24, 22);
        w.gesture(Gesture::Down(Point::new(80, 400)), ms(0));
        // Fast upward: a row per 16 ms.
        for i in 1..=4 {
            w.gesture(
                Gesture::Move(Point::new(80, 400 - i * 96)),
                ms(i as u64 * 16),
            );
        }
        w.gesture(Gesture::Up(Point::new(80, 16)), ms(70));
        let s = settle(&mut w);
        // Momentum took it beyond the four rows dragged, past 23 to 0 and on.
        assert!(s.ticked > 0);
        let v = s.edited.expect("edited");
        assert!((0..24).contains(&v));
        assert_ne!(v, 22 + 4 - 24, "momentum should carry it further");
    }

    #[test]
    fn there_and_back_ticks_twice_and_reports_as_slint() {
        let mut w = WheelState::new(60, 10);
        let mut ticks = w.gesture(Gesture::Down(Point::new(80, 240)), ms(0)).ticked;
        ticks += w
            .gesture(Gesture::Move(Point::new(80, 140)), ms(500))
            .ticked;
        ticks += w
            .gesture(Gesture::Move(Point::new(80, 240)), ms(1000))
            .ticked;
        ticks += w.gesture(Gesture::Up(Point::new(80, 240)), ms(1500)).ticked;
        let s = settle(&mut w);
        // Past 11 and back: two clicks, value 10; Slint reports `edited`
        // all the same (any change set `unreported`).
        assert_eq!(ticks + s.ticked, 2);
        assert_eq!(w.value(), 10);
        assert_eq!(s.edited, Some(10));
    }
}
