//! Step 0 of the Slint → buoyant migration (go/no-go, `feat/buoyant-ui`):
//! `wakey_ui`'s spike pages, laid out by buoyant, recorded and drawn line
//! by line through the PPA into the panel's frame buffers, with their
//! costs in the log:
//!
//! - the keyboard page (~35 keys): layout, recording, full repaint, and a
//!   held key moving along a row;
//! - the clock page: full repaint over the dithered sky, then the seconds
//!   ticking for 10 s (what each tick repaints and costs);
//! - the `app` task's stack high-water mark.
//!
//! `cargo run --release --bin buoyant_spike`

use core::time::Duration;
use embassy_time::{Instant, Timer};
use esp_idf_svc::sys;
use wakey::board::Board;
use wakey::display::Display;
use wakey::display::dma2d::Picture;
use wakey::display::ppa::{PpaRotator, Target};
use wakey_ui::damage::Region;
use wakey_ui::spike::{self, ClockState, KeyboardState, Scene};
use wakey_ui::{DisplayList, Rect, raster};

fn main() -> ! {
    wakey::runtime::start(|spawner| spawner.spawn(app().unwrap()))
}

/// Milliseconds since `t0`, with a fraction.
fn ms(t0: Instant) -> f32 {
    t0.elapsed().as_micros() as f32 / 1000.0
}

/// Minimum and median of `v`, ms.
fn min_median(v: &mut [f32]) -> (f32, f32) {
    v.sort_by(f32::total_cmp);
    (v[0], v[v.len() / 2])
}

/// Bytes of the current task's stack never used so far.
fn stack_left() -> u32 {
    // SAFETY: a query about the calling task (null handle).
    unsafe { sys::uxTaskGetStackHighWaterMark(core::ptr::null_mut()) }
}

/// Draws `region` of `list` into the next frame buffer and shows it;
/// returns the time spent drawing (ms) and the lines drawn.
async fn draw(
    display: &mut Display,
    rot: &mut PpaRotator,
    list: &DisplayList,
    region: &Region,
) -> (f32, u32) {
    let fb = display.back_buffer().await.as_mut_ptr();
    let target = Target::frame_buffer(Picture::frame_buffer(fb));
    let t0 = Instant::now();
    let mut spans = Vec::new();
    let bb = region.bounding_box();
    rot.begin(target);
    for y in bb.y..bb.bottom() {
        region.spans(y, &mut spans);
        for &(a, b) in &spans {
            let px = rot.line(y as usize, a as usize..b as usize);
            spike::sky_line(y, a, px);
            raster::render_span(list, y, a, px);
        }
    }
    rot.finish();
    let took = ms(t0);
    display.present(0..1).expect("present");
    (took, bb.h.max(0) as u32)
}

fn full() -> Region {
    Region::full(Rect::new(0, 0, spike::WIDTH as i32, spike::HEIGHT as i32))
}

#[embassy_executor::task]
async fn app() {
    let Board {
        mut display,
        mut backlight,
        ..
    } = Board::init().expect("board init");
    let mut rot = PpaRotator::new().expect("PPA");
    backlight.set_percent(100).expect("backlight");
    let start = Instant::now();
    let now = || Duration::from_micros(start.elapsed().as_micros());
    log::info!("spike: stack left at start {} bytes", stack_left());

    // ── Keyboard: layout and recording ──────────────────────────────────
    let mut kb = Scene::new(KeyboardState::default(), spike::keyboard_view);
    let (mut layout, mut record) = (Vec::new(), Vec::new());
    for _ in 0..20 {
        let t0 = Instant::now();
        kb.rebuild();
        layout.push(ms(t0));
        let t0 = Instant::now();
        kb.record(now(), &mut Region::default());
        record.push(ms(t0));
    }
    let (l_min, l_med) = min_median(&mut layout);
    let (r_min, r_med) = min_median(&mut record);
    log::info!(
        "spike: keyboard ({} ops): layout min {l_min:.2} med {l_med:.2} ms, record min {r_min:.2} med {r_med:.2} ms",
        kb.list().ops.len()
    );

    // ── Keyboard: full repaint, both buffers ────────────────────────────
    let mut times = Vec::new();
    for _ in 0..6 {
        times.push(draw(&mut display, &mut rot, kb.list(), &full()).await.0);
    }
    let (f_min, f_med) = min_median(&mut times);
    log::info!("spike: keyboard full repaint min {f_min:.1} med {f_med:.1} ms");
    Timer::after_millis(1000).await;

    // ── Keyboard: a held key moving along the second row ────────────────
    for key in ["a", "s", "d", "f", "g", "h", "j", "k", "l", "'"] {
        kb.state_mut().pressed = Some(key);
        let t0 = Instant::now();
        let mut region = Region::default();
        kb.record(now(), &mut region);
        let rec = ms(t0);
        let (drawn, lines) = draw(&mut display, &mut rot, kb.list(), &region).await;
        log::info!(
            "spike: key {key}: rebuild+record {rec:.2} ms, draw {drawn:.1} ms, {lines} lines, {:?}",
            region.rects()
        );
        Timer::after_millis(150).await;
    }
    log::info!("spike: stack left after keyboard {} bytes", stack_left());

    // ── Clock: full repaint over the sky ────────────────────────────────
    let state = ClockState {
        time: "07:42".into(),
        seconds: "00".into(),
        date: "Tuesday, 1 December".into(),
    };
    let mut clock = Scene::new(state, spike::clock_view);
    clock.record(now(), &mut Region::default());
    let mut times = Vec::new();
    for _ in 0..6 {
        times.push(draw(&mut display, &mut rot, clock.list(), &full()).await.0);
    }
    let (f_min, f_med) = min_median(&mut times);
    log::info!("spike: clock full repaint min {f_min:.1} med {f_med:.1} ms");

    // ── Clock: the seconds ticking ──────────────────────────────────────
    for s in 1..=10 {
        Timer::after_millis(1000).await;
        clock.state_mut().seconds = format!("{s:02}");
        let t0 = Instant::now();
        let mut region = Region::default();
        clock.record(now(), &mut region);
        let rec = ms(t0);
        let (drawn, lines) = draw(&mut display, &mut rot, clock.list(), &region).await;
        log::info!(
            "spike: tick {s:02}: rebuild+record {rec:.2} ms, draw {drawn:.2} ms, {lines} lines, {:?}",
            region.rects()
        );
        // The other buffer catches up (the same changes, a frame later).
        let mut region = Region::default();
        clock.record(now(), &mut region);
        draw(&mut display, &mut rot, clock.list(), &region).await;
    }
    log::info!("spike: stack left at the end {} bytes", stack_left());
    log::info!("spike: done");
    loop {
        Timer::after_secs(60).await;
    }
}
