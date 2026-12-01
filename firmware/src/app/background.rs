//! The clock face's background: the sky, or with photos on (settings page,
//! `config.json`'s `background`) the photos in `images/`, one after the
//! other, each for `change_min` minutes, in the order of their names.
//!
//! The photo is drawn behind the page by `ui::backdrop`, which loads it in
//! idle time once the list layer has lent it its ring (only while the clock
//! page is shown). Changes fade ([`FADE`]): from the sky to the first photo
//! the sky's alpha goes down (the clock page's `sky_alpha`), between photos the
//! backdrop blends the two, a step per frame (each a full repaint, ~0.1 s).
//! While the display sleeps the photo does not change. Back to the clock
//! from a list's page, the photo is loaded before the slide starts
//! ([`before_clock`]), so the clock comes in with it, not with the sky.

use super::pages::{self, UiState};
use super::screens::{AppWindow, Page};
use super::{Ctx, clock_screen};
use crate::ui::timer::{Timer, TimerMode};
use crate::ui::{backdrop, power};
use crate::{clock, photos};
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long a change takes.
const FADE: Duration = Duration::from_millis(1500);
/// Minutes per photo the settings page offers (`Settings.photos-change`).
pub const CHANGE_MIN: [u16; 4] = [1, 5, 15, 60];

#[derive(Clone, Copy, PartialEq)]
enum Fade {
    /// The sky gives way to the first photo.
    In,
    /// One photo to the next.
    Cross,
    /// The photo gives way to the sky.
    Out,
}

struct State {
    pictures: Vec<PathBuf>,
    /// `photos::version` the list was read at.
    version: Option<u32>,
    /// The photo shown (or to show), in `pictures`.
    index: usize,
    /// When it came.
    since: Instant,
    fade: Option<(Fade, Instant)>,
    /// Photos are on and there are some.
    on: bool,
}

thread_local! {
    /// The state, for [`before_clock`] (UI thread only).
    static STATE: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
    /// How much of the sky covers the photo: 1 no photo, 0 only the photo.
    static SKY_ALPHA: Cell<f32> = const { Cell::new(1.0) };
}

/// How much of the sky covers the photo behind the clock page.
pub fn sky_alpha() -> f32 {
    SKY_ALPHA.get()
}

/// Sets it on the page (a change repaints all of it).
#[allow(clippy::float_cmp)] // the same value set again
fn set_sky_alpha(alpha: f32) {
    if SKY_ALPHA.replace(alpha) != alpha {
        pages::post(move |s: &mut UiState| s.clock.sky_alpha = alpha);
    }
}

/// Keeps the background going while alive.
pub struct Background {
    _tick: Timer,
    _fade: Rc<Timer>,
}

pub fn start(window: &AppWindow, ctx: &Rc<Ctx>) -> Background {
    let state = Rc::new(RefCell::new(State {
        pictures: Vec::new(),
        version: None,
        index: 0,
        since: Instant::now(),
        fade: None,
        on: false,
    }));
    STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    let fade = Rc::new(Timer::default());
    let tick = Timer::default();
    let (weak, ctx, fade_timer) = (window.as_weak(), ctx.clone(), fade.clone());
    tick.start(TimerMode::Repeated, Duration::from_millis(250), move || {
        if let Some(window) = weak.upgrade() {
            self::tick(&window, &ctx, &state, &fade_timer);
        }
    });
    Background {
        _tick: tick,
        _fade: fade,
    }
}

/// The picture on the clock face now (or next, when the clock shows),
/// `None` with photos off or none there.
pub fn current_picture() -> Option<PathBuf> {
    let state = STATE.with(|s| s.borrow().clone())?;
    let st = state.try_borrow().ok()?;
    if !st.on || st.pictures.is_empty() {
        return None;
    }
    Some(st.pictures[st.index % st.pictures.len()].clone())
}

/// Reads the list of pictures again if it changed.
fn refresh(st: &mut State) {
    let version = photos::version();
    if st.version != Some(version) {
        // The photo it was at stays (its place may move: one before it was
        // deleted or added); a deleted one is followed by the next.
        let at = st.pictures.get(st.index).cloned();
        st.pictures = photos::pictures();
        st.version = Some(version);
        if let Some(at) = at {
            let i = st.pictures.binary_search(&at).unwrap_or_else(|i| i);
            st.index = if st.pictures.is_empty() {
                0
            } else {
                i % st.pictures.len()
            };
        }
        backdrop::forget_failures();
        log::info!("background: {} photos", st.pictures.len());
    }
}

/// The clock page is about to be shown (from `show_page`, before the
/// slide): with photos on, the ring is taken and the photo loaded now
/// (~0.2 s before the slide starts), so the clock comes in with it (a list
/// still moving stops: `backdrop::take_now`).
pub fn before_clock(ctx: &Ctx) {
    let Some(state) = STATE.with(|s| s.borrow().clone()) else {
        return;
    };
    let Ok(mut st) = state.try_borrow_mut() else {
        return;
    };
    refresh(&mut st);
    if !ctx.background.get().photos || st.pictures.is_empty() {
        return;
    }
    backdrop::set_wanted(true);
    if !backdrop::take_now() {
        return;
    }
    st.index %= st.pictures.len();
    let current = st.pictures[st.index].clone();
    let t = Instant::now();
    let kept = backdrop::shown().as_ref() == Some(&current);
    let shown = kept || (backdrop::load_now(&current) && backdrop::show(&current));
    if shown && !kept {
        // Its full time from now: a change due while the clock was away
        // would cross over right after the slide.
        st.since = Instant::now();
    }
    if shown {
        // No fade: it is there when the slide brings the clock in.
        backdrop::set_mix(1.0);
        set_sky_alpha(0.0);
        log::info!(
            "background: photo ready for the clock in {} ms",
            t.elapsed().as_millis()
        );
    }
}

fn tick(window: &AppWindow, ctx: &Rc<Ctx>, state: &Rc<RefCell<State>>, timer: &Rc<Timer>) {
    let mut st = state.borrow_mut();
    refresh(&mut st);
    let on = ctx.background.get().photos && !st.pictures.is_empty();
    st.on = on;
    let page = window.get_page();
    let on_clock = page == Page::Clock;
    // Kept over the settings too (they need no list): back on the clock,
    // the photo is there at once.
    // A fade-out still shows the photo: the ring stays lent until it ends
    // (taken back earlier, the half-transparent sky would be drawn over
    // whatever the line buffers last held).
    let fading_out = matches!(st.fade, Some((Fade::Out, _)));
    backdrop::set_wanted((on || fading_out) && matches!(page, Page::Clock | Page::Settings));
    if st.fade.is_some() {
        // The fade timer ends it.
        return;
    }
    if on && page == Page::Settings && backdrop::lent() {
        // Shown again when the clock is; no changes meanwhile.
        return;
    }
    if !on || !on_clock || !backdrop::lent() {
        if sky_alpha() < 1.0 {
            if on_clock && backdrop::shown().is_some() {
                // Photos switched off on the clock page: the sky comes back.
                clock_screen::set_sky(ctx.location, minute_now());
                begin(window, &mut st, state, timer, Fade::Out);
            } else {
                // Nothing behind the page any more (another page took the
                // ring): the sky at once.
                set_sky_alpha(1.0);
                backdrop::hide();
            }
        }
        return;
    }
    let n = st.pictures.len();
    st.index %= n;
    let current = st.pictures[st.index].clone();
    match backdrop::shown() {
        None => {
            if backdrop::prepare(&current) && backdrop::show(&current) {
                st.since = Instant::now();
                begin(window, &mut st, state, timer, Fade::In);
            }
        }
        // The photo shown was deleted.
        Some(shown) if !st.pictures.contains(&shown) => {
            if backdrop::prepare(&current) && backdrop::show(&current) {
                st.since = Instant::now();
                begin(window, &mut st, state, timer, Fade::Cross);
            }
        }
        Some(_) if n > 1 => {
            // The next one is loaded ahead, then shown when it is due.
            let next = st.pictures[(st.index + 1) % n].clone();
            let minutes = u64::from(ctx.background.get().change_min);
            let due = st.since.elapsed() >= Duration::from_secs(minutes * 60) && !power::asleep();
            if backdrop::prepare(&next) && due && backdrop::show(&next) {
                st.index = (st.index + 1) % n;
                st.since = Instant::now();
                log::info!("background: next photo {}", next.display());
                begin(window, &mut st, state, timer, Fade::Cross);
            }
        }
        Some(_) => {}
    }
}

/// Unix time at the start of this minute (the sky's time).
fn minute_now() -> i64 {
    let unix = clock::moment().unix;
    unix - unix.rem_euclid(60)
}

/// Starts a fade, stepped by `timer` until [`FADE`] is over.
fn begin(
    window: &AppWindow,
    st: &mut State,
    state: &Rc<RefCell<State>>,
    timer: &Rc<Timer>,
    kind: Fade,
) {
    st.fade = Some((kind, Instant::now()));
    let (weak, state) = (window.as_weak(), state.clone());
    let me = Rc::downgrade(timer);
    // Faster than the frames come: each step is the frame's own time.
    timer.start(TimerMode::Repeated, Duration::from_millis(30), move || {
        if weak.upgrade().is_none() {
            return;
        }
        let mut st = state.borrow_mut();
        let Some((kind, started)) = st.fade else {
            return;
        };
        let t = (started.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0);
        // Ease in and out.
        let e = t * t * (3.0 - 2.0 * t);
        match kind {
            Fade::In => set_sky_alpha(1.0 - e),
            Fade::Out => set_sky_alpha(e),
            Fade::Cross => {
                backdrop::set_mix(e);
                // The photo changed under the page.
                pages::repaint_all();
            }
        }
        if t >= 1.0 {
            if kind == Fade::Out {
                backdrop::hide();
            }
            st.fade = None;
            if let Some(timer) = me.upgrade() {
                timer.stop();
            }
        }
    });
}
