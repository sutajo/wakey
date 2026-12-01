//! Scripted touch gestures for measuring the UI on the device (feature
//! `ui-bench`). Ten seconds after boot it taps the clock face for the
//! cogwheel, opens the settings, shows the Photos tab (AirDrop starts),
//! opens the photo grid, selects the first photo, asks to delete it and
//! cancels (nothing is deleted), and goes back. Then it opens the alarm list from the clock page, holds a row
//! (the first press must repaint only that row, twice: no slide), flings
//! the list, stops a fling with a tap (must not open the alarm), flings
//! back, presses, swipes a row (it springs back), toggles a switch twice
//! (saved; the state ends as it began), turns the minute wheel of an alarm
//! (clicks) and goes back, with the per-frame trace (`ui::trace`) on. The
//! gestures go through the touch queue like real ones. Each step is logged
//! as `bench: <step>`; the frames after it belong to that step.
//!
//! The positions follow the layouts in `ui/wakey/clock_page.slint`,
//! `ui/wakey/settings_page.slint`, `ui/wakey/alarm_list.slint` and
//! `ui/wakey/alarm_page.slint`. The list needs at least two alarms, and
//! more than fit the screen (four) for the scroll steps: a list that fits
//! does not scroll (the tap meant to stop a fling then opens an alarm, and
//! the steps after it land on other pages).

use crate::ui::input::{EVENTS, Phase, TouchEvent};
use crate::ui::trace;
use core::sync::atomic::Ordering::Relaxed;
use embassy_time::{Instant, Timer};

/// The alarm line on the clock page (opens the list).
const CLOCK_ALARM_LINE: (f32, f32) = (640.0, 652.0);
/// "‹ Clock" on the list page.
const LIST_BACK: (f32, f32) = (140.0, 64.0);
/// The middle of the first row's text, and its switch.
const FIRST_ROW: (f32, f32) = (600.0, 210.0);
const FIRST_SWITCH: (f32, f32) = (1150.0, 210.0);
/// A point in the lower part of the list.
const LOWER_LIST: (f32, f32) = (640.0, 600.0);
/// The alarm page's minute wheel, and "Cancel".
const MINUTE_WHEEL: (f32, f32) = (420.0, 450.0);
const ALARM_CANCEL: (f32, f32) = (140.0, 64.0);
/// The alarm page's Monday chip.
const MONDAY_CHIP: (f32, f32) = (588.0, 428.0);
/// The alarm page's sound row; on the sound page the tabs, the volume
/// slider's middle, the 60 s fade-in pill and "‹ Alarm".
const SOUND_ROW: (f32, f32) = (900.0, 600.0);
const TIDAL_TAB: (f32, f32) = (535.0, 176.0);
const FILES_TAB: (f32, f32) = (205.0, 176.0);
const VOLUME: (f32, f32) = (966.0, 260.0);
const FADE_60: (f32, f32) = (1172.0, 456.0);
const SOUND_BACK: (f32, f32) = (140.0, 64.0);
/// The list's "+ New", the alarm page's Name row, and on the name page
/// (buoyant's) the keys W, a, k, e (English rows) and "Done".
const NEW_ALARM: (f32, f32) = (1136.0, 64.0);
const NAME_ROW: (f32, f32) = (1000.0, 188.0);
const NAME_KEYS: [(f32, f32); 4] = [
    (262.0, 304.0),
    (208.0, 400.0),
    (964.0, 400.0),
    (370.0, 304.0),
];
const NAME_DONE: (f32, f32) = (1136.0, 64.0);
/// Anywhere on the clock face (shows the cogwheel), the cogwheel, the
/// settings' Photos tab and "‹ Clock" there.
const CLOCK_FACE: (f32, f32) = (640.0, 300.0);
const COGWHEEL: (f32, f32) = (1210.0, 68.0);
const WIFI_TAB: (f32, f32) = (200.0, 280.0);
const PHOTOS_TAB: (f32, f32) = (200.0, 376.0);
const SETTINGS_BACK: (f32, f32) = (140.0, 64.0);
/// The Photos tab's "Show all"; in the photo grid the first tile, "Delete",
/// the question's "Cancel" and "‹ Settings".
const SHOW_ALL: (f32, f32) = (1100.0, 538.0);
const FIRST_TILE: (f32, f32) = (181.0, 212.0);
const GRID_DELETE: (f32, f32) = (1126.0, 64.0);
const QUESTION_CANCEL: (f32, f32) = (479.0, 436.0);
const GRID_BACK: (f32, f32) = (140.0, 64.0);

async fn send(phase: Phase, (x, y): (f32, f32)) {
    let at = Instant::now();
    // A touch as the touch thread's: the idle time starts again (else the
    // pages close after 60 s of bench, and the display sleeps).
    crate::ui::input::restart_idle();
    EVENTS.send(TouchEvent { phase, x, y, at }).await;
}

async fn tap(at: (f32, f32)) {
    send(Phase::Down, at).await;
    Timer::after_millis(60).await;
    send(Phase::Up, at).await;
}

/// A drag from `from` by (`dx`, `dy`) in `steps` touch polls of 10 ms.
async fn drag(from: (f32, f32), (dx, dy): (f32, f32), steps: u32) {
    send(Phase::Down, from).await;
    for i in 1..=steps {
        Timer::after_millis(10).await;
        let f = i as f32 / steps as f32;
        send(Phase::Move, (from.0 + dx * f, from.1 + dy * f)).await;
    }
    Timer::after_millis(10).await;
    send(Phase::Up, (from.0 + dx, from.1 + dy)).await;
}

/// A touch held for 400 ms, then moved 30 px down and lifted: the row
/// lights up, and the move turns the touch into a scroll, so lifting does
/// not open the alarm.
async fn hold_then_move(at: (f32, f32)) {
    let moved = (at.0, at.1 + 30.0);
    send(Phase::Down, at).await;
    Timer::after_millis(400).await;
    send(Phase::Move, moved).await;
    Timer::after_millis(100).await;
    send(Phase::Up, moved).await;
}

/// Waits `wait_ms` (the previous step settles), then logs the next step.
async fn step(name: &str, wait_ms: u64) {
    Timer::after_millis(wait_ms).await;
    log::info!("bench: {name}");
}

#[embassy_executor::task]
pub async fn run() {
    Timer::after_secs(10).await;
    trace::ENABLED.store(true, Relaxed);

    step("cogwheel", 0).await;
    tap(CLOCK_FACE).await;
    step("settings", 800).await;
    tap(COGWHEEL).await;
    // Its values refreshed every second (only a changed one repaints).
    step("wifi tab", 1500).await;
    tap(WIFI_TAB).await;
    step("photos tab", 3000).await;
    tap(PHOTOS_TAB).await;
    // AirDrop takes ~6 s to be ready.
    step("photo grid", 10_000).await;
    tap(SHOW_ALL).await;
    // Selects the first photo, asks to delete it and cancels: nothing is
    // deleted.
    step("select a photo", 2000).await;
    tap(FIRST_TILE).await;
    step("delete", 1500).await;
    tap(GRID_DELETE).await;
    step("cancel", 1500).await;
    tap(QUESTION_CANCEL).await;
    // Scrolls the grid (more photos than fit) down and back.
    step("scroll grid", 1500).await;
    drag((640.0, 600.0), (0.0, -400.0), 15).await;
    step("scroll grid back", 3000).await;
    drag((640.0, 200.0), (0.0, 400.0), 15).await;
    step("back to settings", 3000).await;
    tap(GRID_BACK).await;
    step("back from settings", 1500).await;
    tap(SETTINGS_BACK).await;

    step("open list", 3000).await;
    tap(CLOCK_ALARM_LINE).await;
    // As "press" below, but the first touch on the fresh page.
    step("first press", 1500).await;
    hold_then_move(FIRST_ROW).await;
    step("fling up", 1500).await;
    drag(LOWER_LIST, (0.0, -300.0), 15).await;
    // A tap while it still moves only stops it.
    step("catch fling", 300).await;
    tap(FIRST_ROW).await;
    step("fling down", 2000).await;
    drag((LOWER_LIST.0, LOWER_LIST.1 - 300.0), (0.0, 300.0), 15).await;
    step("press", 3000).await;
    hold_then_move(FIRST_ROW).await;
    // Short of the delete threshold: springs back.
    step("swipe row", 1500).await;
    drag(FIRST_ROW, (-300.0, 0.0), 20).await;
    step("toggle switch", 1500).await;
    tap(FIRST_SWITCH).await;
    step("toggle back", 1500).await;
    tap(FIRST_SWITCH).await;
    // A new alarm's name typed on the keyboard (the name page, on
    // buoyant), then back to the list without saving.
    step("new alarm", 1500).await;
    tap(NEW_ALARM).await;
    step("name page", 1500).await;
    tap(NAME_ROW).await;
    step("typing", 1500).await;
    for key in NAME_KEYS {
        tap(key).await;
        Timer::after_millis(300).await;
    }
    step("name done", 1000).await;
    tap(NAME_DONE).await;
    // Back on the new alarm (buoyant): a day, then the minute wheel turned
    // with momentum (it clicks and coasts).
    step("day chip", 1500).await;
    tap(MONDAY_CHIP).await;
    step("new alarm wheel", 1000).await;
    drag(MINUTE_WHEEL, (0.0, -200.0), 20).await;
    // Its sound page (no preview: it would sound): the tabs, the volume,
    // the fade-in, back.
    step("sound page", 2500).await;
    tap(SOUND_ROW).await;
    step("tidal tab", 1500).await;
    tap(TIDAL_TAB).await;
    step("files tab", 1500).await;
    tap(FILES_TAB).await;
    step("volume", 1500).await;
    drag(VOLUME, (120.0, 0.0), 20).await;
    step("fade-in", 1000).await;
    tap(FADE_60).await;
    step("sound back", 1000).await;
    tap(SOUND_BACK).await;
    step("alarm cancel", 2500).await;
    tap(ALARM_CANCEL).await;
    // Opens an alarm and turns the minute wheel: the log shows
    // `click: amplifier on` (the clicks reach the speaker's driver).
    step("wheel", 1500).await;
    tap(FIRST_ROW).await;
    Timer::after_millis(1000).await;
    drag(MINUTE_WHEEL, (0.0, -200.0), 20).await;
    Timer::after_millis(1500).await;
    tap(ALARM_CANCEL).await;
    step("back to clock", 1500).await;
    tap(LIST_BACK).await;

    step("done", 1500).await;
    trace::ENABLED.store(false, Relaxed);
}

/// Without alarms (no microSD card): sample ones in memory, more than the
/// list shows (its scroll and swipe steps need them), set hours from now so
/// none rings during the run. Nothing is saved (a toggle or delete reports
/// the failure, as it would).
pub fn with_sample_alarms(mut config: wakey_core::config::Config) -> wakey_core::config::Config {
    use wakey_core::alarm::AlarmConfig;
    if !config.alarms.is_empty() {
        return config;
    }
    const NAMES: [&str; 8] = ["Work", "", "Yoga", "Weekend", "Medication", "", "Run", ""];
    const DAYS: [[u8; 7]; 4] = [
        [1, 1, 1, 1, 1, 0, 0],
        [0, 0, 1, 1, 1, 0, 0],
        [1, 0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 1, 1],
    ];
    let hour = u32::from(crate::clock::moment().local.hour);
    config.alarms = (0..8u32)
        .map(|i| AlarmConfig {
            id: i + 1,
            name: NAMES[i as usize].into(),
            enabled: i % 3 != 2,
            hour: ((hour + 3 + i) % 24) as u8,
            minute: (i * 7 % 60) as u8,
            weekdays: DAYS[i as usize % DAYS.len()],
            ..AlarmConfig::default()
        })
        .collect();
    log::info!("bench: {} sample alarms (not saved)", config.alarms.len());
    config
}
