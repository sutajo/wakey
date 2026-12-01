//! UI bench (`wakey_ui::pages::bench`): a clock, a continuous animation
//! and a 300-row list scrolled by touch (drag, fling, overscroll). The list
//! is composed by the list layer (rows pre-rendered into a ring, scrolled
//! by 2D-DMA), everything else by the page. Frame statistics are logged once
//! per second and shown on screen. Target: the panel's rate while
//! scrolling.
//!
//! `cargo run --release --bin ui_bench`

use core::time::Duration;
use embassy_time::Instant;
use std::rc::Rc;
use wakey::board::Board;
use wakey::display::ppa::{PpaRotator, Target};
use wakey::ui::buoyant::{BuoyantScreen, OffscreenScene, SceneState};
use wakey::ui::input::{self, TouchEvent};
use wakey::ui::list_layer::{Layout, ListLayer, ListSource, SwipeEnd, SwipePart};
use wakey::ui::screen::{Offscreen, Rendered, Screen};
use wakey::ui::{render_loop, stats};
use wakey_ui::Color;
use wakey_ui::buoyant::focus::DefaultFocus;
use wakey_ui::buoyant::render::AnimatedJoin;
use wakey_ui::buoyant::view::View;
use wakey_ui::pages::bench::{self, BenchState, TrackState};

const ROWS: usize = 300;

/// The bench's rows: generated text and colours, never changing.
struct Tracks {
    scene: Rc<dyn SceneState<TrackState>>,
}

impl ListSource for Tracks {
    fn shown(&self) -> bool {
        true
    }
    fn rows(&self) -> usize {
        ROWS
    }
    fn stamp(&self, _: usize) -> u64 {
        0
    }
    fn prepare(&mut self, i: usize) {
        const ARTISTS: [&str; 5] = [
            "Ada Lovelace",
            "Café Tacvba",
            "Björk",
            "Sigur Rós",
            "Mötley Crüe",
        ];
        self.scene.update(&|t: &mut TrackState| {
            t.index = i;
            t.title = format!("Track {:03} – Morgenstund", i + 1);
            t.artist = ARTISTS[i % ARTISTS.len()].into();
            t.tint = Color::rgb(
                (i * 37 % 256) as u8,
                (i * 91 % 256) as u8,
                (i * 53 % 256) as u8,
            );
        });
    }
    fn offset(&self) -> f32 {
        0.0
    }
    fn prepare_swipe(&mut self, _: usize, _: SwipePart) {}
    fn layer_started(&mut self) {}
    fn scroll_ended(&mut self, _: f32) {}
    fn swipe_ended(&mut self, _: usize, _: SwipeEnd) {}
}

/// The page, its dot moved every frame and its clock and statistics every
/// second.
struct Bench<V: View<Color, BenchState>, F> {
    page: BuoyantScreen<BenchState, V, F>,
    start: Instant,
    second: Option<u64>,
    variant: wakey::display::PanelVariant,
}

impl<V, F> Screen for Bench<V, F>
where
    V: View<Color, BenchState>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&BenchState) -> V,
{
    fn pointer(&mut self, ev: &TouchEvent) {
        self.page.pointer(ev);
    }

    fn cancel(&mut self) {
        self.page.cancel();
    }

    fn update(&mut self) {
        let t = self.start.elapsed().as_millis() as f32 / 1000.0;
        // To and fro every 3 s, across the left half.
        let swing = (t / 3.0 * core::f32::consts::TAU).sin();
        let dot_x = (640 - 48) / 2 + ((640.0 / 2.0 - 60.0) * swing).round() as i32;
        let s = Instant::now().as_secs();
        let second = (self.second != Some(s)).then(|| {
            self.second = Some(s);
            let (fps, render_ms) = stats::last();
            (
                format!("{:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60),
                format!(
                    "{fps:.1} fps · render {render_ms:.1} ms · {:?}",
                    self.variant
                ),
            )
        });
        let mut state = self.page.state_mut();
        state.dot_x = dot_x;
        if let Some((time, stats)) = second {
            state.time = time;
            state.stats = stats;
        }
    }

    fn animating(&self) -> bool {
        // The dot never rests.
        true
    }

    fn next_timer(&self) -> Option<Duration> {
        None
    }

    fn request_redraw(&mut self) {
        self.page.request_redraw();
    }

    fn render(
        &mut self,
        rot: &mut PpaRotator,
        target: Target,
        all: bool,
        poll: &mut dyn FnMut(),
    ) -> Option<Rendered> {
        self.page.render(rot, target, all, poll)
    }
}

fn main() -> ! {
    wakey::runtime::start(|spawner| spawner.spawn(app().unwrap()))
}

#[embassy_executor::task]
async fn app() {
    let Board {
        display,
        mut backlight,
        i2c,
        ioexp,
        ..
    } = Board::init().expect("board init");
    let variant = display.variant();
    input::start(i2c, ioexp, variant);
    let mut rot = PpaRotator::new().expect("PPA");

    // The list: a scene of one row, rendered again for each row that
    // scrolls into view.
    let scene = Rc::new(OffscreenScene::new(
        TrackState::default(),
        bench::track_row,
        bench::LIST_W,
        bench::ROW_H,
    ));
    let layout = Layout {
        x: bench::LIST_X as usize,
        y: 0,
        width: bench::LIST_W as usize,
        height: 720,
        row_h: bench::ROW_H as usize,
        slots: 64,
        slop: 12.0,
        background: bench::LIST_BACKGROUND.rgb565(),
        page_draws_still: false,
        // The layer has every touch: it only scrolls.
        swipe: false,
        row_radius: 0,
        corners: None,
        frames: None,
    };
    let rows = Tracks {
        scene: scene.clone(),
    };
    let mut list = ListLayer::new(layout, scene as Rc<dyn Offscreen>, rows);
    list.prerender(&mut rot);

    let screen = Bench {
        page: BuoyantScreen::new(BenchState::default(), bench::view),
        start: Instant::now(),
        second: None,
        variant,
    };
    backlight.set_percent(100).expect("backlight");
    render_loop::run(screen, display, &mut rot, Some(&mut list)).await
}
