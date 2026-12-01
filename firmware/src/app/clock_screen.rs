//! The clock screen's view model (`wakey_ui::pages::clock`, on buoyant):
//! once a second, aligned to the clock's second, the alarm is advanced and
//! the time, date, alarm, the sky (`wakey_core::sky`, from the sun's
//! elevation at the configured place) and the missing-speaker and
//! missing-network flags go to the page. The page repaints only what
//! changed (a seconds tick: the seconds). The ringing controls are on this
//! screen too: a tap snoozes, holding the stop button for 1.5 s stops.

use super::alarm::View;
use super::pages::{self, UiState};
use super::screens::{AppWindow, Page};
use super::{Ctx, alarm_list, settings_page, show_page, texts};
use crate::audio::uac::UsbAudio;
use crate::clock;
use crate::net::{Status, Wifi};
use crate::ui::timer::{Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use wakey_core::alarm::Input;
use wakey_core::datetime::DateTime;
use wakey_core::lang::fill;
use wakey_core::sky;
use wakey_ui::Color;
use wakey_ui::pages::clock::{AlarmPhase, ClockAction, ClockLabels};

/// How long the cogwheel stays after the last tap.
const COG_SHOWN: Duration = Duration::from_secs(10);
/// How long the stop button must be held.
const STOP_HOLD: Duration = Duration::from_millis(1500);

/// Keeps the screen updating while alive.
pub struct Ticker {
    _align: Timer,
    _every_second: Rc<Timer>,
    /// `sky-demo` builds: runs the sky through the day.
    _sky_demo: Option<Timer>,
}

thread_local! {
    /// Brings the page up to date (after an input to the alarm).
    static REFRESH: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    /// Hides the cogwheel 10 s after the last tap.
    static COG: Timer = Timer::default();
    /// Stops the alarm when the button was held long enough.
    static STOP: Timer = Timer::default();
    /// The sky's middle colour (the slide's background towards the clock).
    static SKY_MIDDLE: Cell<Color> = const { Cell::new(Color::hex(0x1a0b40)) };
    /// What was last posted, so a tick posts only what changed.
    static SHOWN: RefCell<Shown> = RefCell::new(Shown::default());
    /// The sky last posted, and whether its bottom is light.
    static SKY: Cell<Option<([Color; 5], bool)>> = const { Cell::new(None) };
}

/// The page's values as last posted.
#[derive(Clone, Default, PartialEq)]
struct Shown {
    time: String,
    seconds: String,
    date: String,
    alarm: String,
    phase: AlarmPhase,
    snoozes_left: u8,
    snooze_hint: String,
    no_speaker: bool,
    no_network: bool,
}

/// Fills the screen now and then every second. When the alarm rings, the
/// clock page is shown.
pub fn start(window: &AppWindow, ctx: &Rc<Ctx>, speaker: UsbAudio, wifi: Wifi) -> Ticker {
    let l = &texts::get().labels;
    let labels = ClockLabels {
        stop_hint: l.stop_hint.clone(),
        hold_to_stop: l.hold_to_stop.clone(),
    };
    pages::post(move |s: &mut UiState| s.clock.labels = labels);
    let alarm = ctx.alarm.clone();
    let refresh: Rc<dyn Fn()> = {
        let ctx = ctx.clone();
        Rc::new(move || {
            if let Some(window) = ctx.window.upgrade() {
                update(&window, &ctx, &speaker, &wifi);
            }
        })
    };
    REFRESH.with(|r| *r.borrow_mut() = Some(refresh.clone()));
    let tick = move || {
        alarm.borrow_mut().tick();
        refresh();
    };
    tick();
    // A one-shot timer to the next full second, then a repeating one.
    let every_second = Rc::new(Timer::default());
    let align = Timer::default();
    let repeat = every_second.clone();
    align.start(
        TimerMode::SingleShot,
        clock::until_next_second() + Duration::from_millis(2),
        move || {
            tick();
            repeat.start(TimerMode::Repeated, Duration::from_secs(1), tick.clone());
        },
    );
    Ticker {
        _align: align,
        _every_second: every_second,
        _sky_demo: cfg!(feature = "sky-demo").then(|| sky_demo(window, ctx.location)),
    }
}

/// Gives the alarm `input`, then brings the page up to date.
fn alarm_input(ctx: &Ctx, input: Input) {
    ctx.alarm.borrow_mut().input(input);
    if let Some(refresh) = REFRESH.with(|r| r.borrow().clone()) {
        refresh();
    }
}

/// What the page did.
pub fn on_action(ctx: &Ctx, action: ClockAction) {
    let Some(window) = ctx.window.upgrade() else {
        return;
    };
    match action {
        ClockAction::Tap => COG.with(|t| {
            t.start(TimerMode::SingleShot, COG_SHOWN, || {
                pages::post(|s: &mut UiState| s.clock.cog_shown = false);
            });
        }),
        ClockAction::Snooze => alarm_input(ctx, Input::Snooze),
        ClockAction::StopHeld(true) => {
            let weak = ctx.window.clone();
            let alarm = ctx.alarm.clone();
            STOP.with(|t| {
                t.start(TimerMode::SingleShot, STOP_HOLD, move || {
                    if weak.upgrade().is_some() {
                        alarm.borrow_mut().input(Input::Stop);
                        if let Some(refresh) = REFRESH.with(|r| r.borrow().clone()) {
                            refresh();
                        }
                    }
                });
            });
        }
        ClockAction::StopHeld(false) => STOP.with(Timer::stop),
        ClockAction::OpenAlarm => alarm_list::open(&window, ctx),
        ClockAction::OpenSettings => settings_page::open(&window, ctx),
    }
}

/// One real minute for the whole of today, the sun as over `place`: the sky
/// steps every 200 ms (~5 minutes of the day), the bottom line shows that
/// time and the sun's elevation.
fn sky_demo(window: &AppWindow, place: sky::Location) -> Timer {
    const DAY_IN: Duration = Duration::from_secs(60);
    const STEP: Duration = Duration::from_millis(200);
    let _ = window;
    let start = Instant::now();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, STEP, move || {
        let now = clock::moment();
        let t = now.local;
        let midnight =
            now.unix - i64::from(t.hour) * 3600 - i64::from(t.minute) * 60 - i64::from(t.second);
        let day_part =
            (start.elapsed().as_millis() % DAY_IN.as_millis()) as f64 / DAY_IN.as_millis() as f64;
        let of_day = (day_part * 86_400.0) as i64;
        let elevation = set_sky(place, midnight + of_day);
        let line = format!(
            "{:02}:{:02} · sun {elevation:.0}°",
            of_day / 3600,
            of_day / 60 % 60
        );
        pages::post(move |s: &mut UiState| s.clock.alarm = line);
    });
    timer
}

/// Sets the sky over `place` for Unix time `unix` (posted only when it
/// changed: a change repaints the screen); returns the sun's elevation.
pub(super) fn set_sky(place: sky::Location, unix: i64) -> f32 {
    let elevation = sky::sun_elevation(unix, place);
    let rising = sky::sun_rising(unix, place);
    let gradient = sky::gradient(elevation, rising);
    let colors = gradient.map(|c| Color::rgb(c.0, c.1, c.2));
    let light = sky::bottom_is_light(&gradient);
    SKY_MIDDLE.set(colors[2]);
    let new = Some((colors, light));
    if SKY.replace(new) != new {
        pages::post(move |s: &mut UiState| {
            s.clock.sky = colors;
            s.clock.bottom_light = light;
        });
    }
    elevation
}

/// The sky's middle colour, RGB565 (what the slide towards the clock shows
/// until the page is drawn).
pub fn sky_middle() -> u16 {
    SKY_MIDDLE.get().rgb565()
}

/// Brings the screen up to the current time and the alarm's state.
fn update(window: &AppWindow, ctx: &Ctx, speaker: &UsbAudio, wifi: &Wifi) {
    let now = clock::moment();
    let t = now.local;
    // The sky changes at most once a minute (a whole-screen repaint): it is
    // computed for the minute, not the second. Not while a photo covers it
    // (`background`): a repaint for nothing.
    if !cfg!(feature = "sky-demo") && super::background::sky_alpha() > 0.0 {
        set_sky(ctx.location, now.unix - now.unix.rem_euclid(60));
    }
    let view = ctx.alarm.borrow().view();
    if matches!(view, View::Ringing { .. }) && window.get_page() != Page::Clock {
        show_page(window, ctx, Page::Clock);
    }
    let (phase, snoozes_left) = match view {
        View::Idle { .. } => (AlarmPhase::Idle, 0),
        View::Ringing { snoozes_left } => (AlarmPhase::Ringing, snoozes_left),
        View::Snoozed { snoozes_left, .. } => (AlarmPhase::Snoozed, snoozes_left),
    };
    let new = Shown {
        time: format!("{:02}:{:02}", t.hour, t.minute),
        seconds: format!("{:02}", t.second),
        date: texts::get().date(&t),
        alarm: alarm_line(&view, &t),
        phase,
        snoozes_left,
        snooze_hint: fill(&texts::get().clock.snooze_hint, &[("n", &snoozes_left)]),
        no_speaker: speaker.missing(),
        // Starting and connecting are not errors (yet).
        no_network: matches!(
            wifi.status(),
            Status::NotConfigured { .. } | Status::Failed { .. }
        ),
    };
    let old = SHOWN.with(|s| s.replace(new.clone()));
    if old == new {
        return;
    }
    let phase_changed = old.phase != new.phase;
    if phase_changed {
        // The stop button of the next alarm starts empty.
        STOP.with(Timer::stop);
    }
    pages::post(move |s: &mut UiState| {
        let c = &mut s.clock;
        c.time = new.time;
        c.seconds = new.seconds;
        c.date = new.date;
        // The sky demo shows its own time there.
        if !cfg!(feature = "sky-demo") {
            c.alarm = new.alarm;
        }
        c.phase = new.phase;
        c.snoozes_left = new.snoozes_left;
        c.snooze_hint = new.snooze_hint;
        c.no_speaker = new.no_speaker;
        c.no_network = new.no_network;
        if phase_changed {
            c.stop_held = false;
        }
    });
}

/// The bottom line: the next alarm ("Tomorrow 07:00"), or the snooze.
fn alarm_line(view: &View, now: &DateTime) -> String {
    let all = texts::get();
    let texts = &all.clock;
    let time = |t: &DateTime| format!("{:02}:{:02}", t.hour, t.minute);
    match view {
        View::Idle { next: None } => texts.no_alarm.clone(),
        View::Idle { next: Some(t) } => {
            let day = if t.date() == now.date() {
                &texts.today
            } else if t.date() == now.add_days(1).date() {
                &texts.tomorrow
            } else {
                all.weekday(t)
            };
            fill(&texts.next_alarm, &[("day", &day), ("time", &time(t))])
        }
        // The page shows what a tap does instead.
        View::Ringing { .. } => String::new(),
        View::Snoozed {
            until,
            snoozes_left: 0,
        } => fill(&texts.snoozed_last, &[("time", &time(until))]),
        View::Snoozed {
            until,
            snoozes_left,
        } => fill(
            &texts.snoozed,
            &[("time", &time(until)), ("n", snoozes_left)],
        ),
    }
}
