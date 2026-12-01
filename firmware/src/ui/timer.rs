//! Timers on the UI thread, run by the render loop between frames (what
//! Slint's `Timer` was): [`run_due`] calls the callbacks whose time has
//! come, [`next_due`] tells the loop how long it may sleep. The API is
//! Slint's: a [`Timer`] runs while it is alive and started; dropping it
//! stops it.

use core::time::Duration;
use embassy_time::Instant;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Once, or again and again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerMode {
    SingleShot,
    Repeated,
}

type Callback = Rc<RefCell<Box<dyn FnMut()>>>;

#[derive(Default)]
struct Inner {
    mode: Cell<Option<TimerMode>>,
    interval: Cell<Duration>,
    due: Cell<Option<Instant>>,
    callback: RefCell<Option<Callback>>,
}

/// A timer: started, it calls its callback after its interval (and again,
/// repeated), on the UI thread.
#[derive(Default)]
pub struct Timer(Rc<Inner>);

thread_local! {
    /// The timers alive (as weak references) and the single shots that
    /// keep themselves alive until they fire.
    static TIMERS: RefCell<Vec<Weak<Inner>>> = const { RefCell::new(Vec::new()) };
    static DETACHED: RefCell<Vec<Rc<Inner>>> = const { RefCell::new(Vec::new()) };
}

fn later(interval: Duration) -> Instant {
    Instant::now() + embassy_time::Duration::from_micros(interval.as_micros() as u64)
}

impl Timer {
    /// Starts (or starts again) with `callback`, first called `interval`
    /// from now.
    pub fn start(&self, mode: TimerMode, interval: Duration, callback: impl FnMut() + 'static) {
        let inner = &self.0;
        let new = inner.mode.get().is_none() && inner.callback.borrow().is_none();
        inner.mode.set(Some(mode));
        inner.interval.set(interval);
        inner.due.set(Some(later(interval)));
        *inner.callback.borrow_mut() = Some(Rc::new(RefCell::new(Box::new(callback))));
        if new {
            TIMERS.with(|t| t.borrow_mut().push(Rc::downgrade(inner)));
        }
    }

    /// Stops it (started again by [`start`](Self::start) or
    /// [`restart`](Self::restart)).
    pub fn stop(&self) {
        self.0.due.set(None);
    }

    /// Starts its interval again from now, with the same callback.
    pub fn restart(&self) {
        if self.0.callback.borrow().is_some() {
            self.0.due.set(Some(later(self.0.interval.get())));
        }
    }

    pub fn running(&self) -> bool {
        self.0.due.get().is_some()
    }

    /// Calls `callback` once, `interval` from now (no handle: it cannot be
    /// stopped).
    pub fn single_shot(interval: Duration, callback: impl FnOnce() + 'static) {
        let timer = Self::default();
        let mut callback = Some(callback);
        timer.start(TimerMode::SingleShot, interval, move || {
            if let Some(f) = callback.take() {
                f();
            }
        });
        DETACHED.with(|d| d.borrow_mut().push(timer.0));
    }
}

/// Calls the callbacks of the timers that are due (a repeated one is due
/// again an interval from now; a callback may start and stop timers).
pub fn run_due() {
    let now = Instant::now();
    let due: Vec<(Rc<Inner>, Callback)> = TIMERS.with(|t| {
        let mut timers = t.borrow_mut();
        timers.retain(|w| w.strong_count() > 0);
        timers
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|i| i.due.get().is_some_and(|d| d <= now))
            .filter_map(|i| {
                let cb = i.callback.borrow().clone()?;
                Some((i, cb))
            })
            .collect()
    });
    for (inner, callback) in due {
        // Not stopped or moved by an earlier callback in this round.
        if !inner.due.get().is_some_and(|d| d <= now) {
            continue;
        }
        match inner.mode.get() {
            Some(TimerMode::Repeated) => inner.due.set(Some(later(inner.interval.get()))),
            _ => inner.due.set(None),
        }
        (callback.borrow_mut())();
    }
    // Single shots that fired let go of themselves.
    DETACHED.with(|d| d.borrow_mut().retain(|i| i.due.get().is_some()));
}

/// How long until the next timer is due (zero: one is due now), if any
/// runs.
pub fn next_due() -> Option<Duration> {
    let now = Instant::now();
    TIMERS.with(|t| {
        t.borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .filter_map(|i| i.due.get())
            .min()
            .map(|d| Duration::from_micros(d.saturating_duration_since(now).as_micros()))
    })
}
