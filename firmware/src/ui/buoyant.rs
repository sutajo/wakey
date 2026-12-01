//! A page on buoyant (`wakey-ui`) as the render loop's [`Screen`].
//!
//! The page is a [`Scene`]: rebuilt from its state, recorded, compared with
//! the previous frame. What changed is drawn line by line as Slint's lines
//! are: each line starts as the backdrop's (the clock face's photo, if
//! one is shown), the page draws over it, then the night dimming.

use super::input::{Phase, TouchEvent};
use super::screen::{Area, Rendered, Screen};
use super::{UI_HEIGHT, UI_WIDTH, backdrop, dim};
use crate::display::ppa::{PpaRotator, Target};
use core::time::Duration;
use embassy_time::Instant;
use wakey_ui::buoyant::focus::DefaultFocus;
use wakey_ui::buoyant::render::AnimatedJoin;
use wakey_ui::buoyant::view::View;
use wakey_ui::damage::Region;
use wakey_ui::scene::{Phase as TouchPhase, Scene};
use wakey_ui::{Color, Rect, raster};

/// The page `view` over `state`, drawn by `wakey-ui`.
pub struct BuoyantScreen<S, V: View<Color, S>, F> {
    scene: Scene<S, V, F>,
    start: Instant,
    /// Where the touch that is down is (a cancel needs a place).
    touching: Option<(i32, i32)>,
    redraw: bool,
    spans: Vec<(i32, i32)>,
}

impl<S, V, F> BuoyantScreen<S, V, F>
where
    S: 'static,
    V: View<Color, S>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&S) -> V,
{
    pub fn new(state: S, view: F) -> Self {
        Self {
            scene: Scene::new(state, view),
            start: Instant::now(),
            touching: None,
            redraw: false,
            spans: Vec::new(),
        }
    }

    /// The page's state; changing it through the returned value rebuilds
    /// the page.
    pub fn state_mut(&mut self) -> wakey_ui::buoyant::app::Tracked<'_, S> {
        self.scene.state_mut()
    }

    pub fn state(&self) -> &S {
        self.scene.state()
    }

    /// The time the page's animations run on.
    pub fn now(&self) -> Duration {
        Duration::from_micros(self.start.elapsed().as_micros())
    }
}

impl<S, V, F> Screen for BuoyantScreen<S, V, F>
where
    S: 'static,
    V: View<Color, S>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&S) -> V,
{
    fn pointer(&mut self, ev: &TouchEvent) {
        let (x, y) = (ev.x.round() as i32, ev.y.round() as i32);
        let phase = match ev.phase {
            Phase::Down => TouchPhase::Started,
            Phase::Move => TouchPhase::Moved,
            Phase::Up => TouchPhase::Ended,
        };
        self.touching = (ev.phase != Phase::Up).then_some((x, y));
        // A wheel's flick needs the touch's time, not the last frame's.
        self.scene.set_time(self.now());
        self.scene.touch(phase, x, y);
    }

    fn cancel(&mut self) {
        if let Some((x, y)) = self.touching.take() {
            self.scene.touch(TouchPhase::Cancelled, x, y);
        }
    }

    fn update(&mut self) {}

    fn animating(&self) -> bool {
        self.scene.animating()
    }

    fn next_timer(&self) -> Option<Duration> {
        None
    }

    fn request_redraw(&mut self) {
        self.redraw = true;
    }

    fn render(
        &mut self,
        rot: &mut PpaRotator,
        target: Target,
        all: bool,
        poll: &mut dyn FnMut(),
    ) -> Option<Rendered> {
        let redraw = core::mem::take(&mut self.redraw);
        if !(all || redraw || self.scene.needs_frame()) {
            return None;
        }
        let now = self.now();
        let mut region = Region::default();
        self.scene.record(now, &mut region);
        if all {
            region = Region::full(Rect::new(0, 0, UI_WIDTH as i32, UI_HEIGHT as i32));
        }
        let mut rendered = Rendered::default();
        if region.is_empty() {
            return Some(rendered);
        }
        let list = self.scene.list();
        let bb = region.bounding_box();
        rot.begin(target);
        for y in bb.y..bb.bottom() {
            region.spans(y, &mut self.spans);
            for &(a, b) in &self.spans {
                poll();
                let range = a as usize..b as usize;
                let px = rot.line(y as usize, range.clone());
                backdrop::fill(y as usize, range, px);
                raster::render_span(list, y, a, px);
                dim::apply(px, a as usize, y as usize);
            }
        }
        rot.finish();
        let area = |r: &Rect| -> Area { (r.x, r.y, r.w as u32, r.h as u32) };
        rendered.bounds = Some(area(&bb));
        for r in region.rects() {
            let _ = rendered.rects.push(area(r));
        }
        Some(rendered)
    }
}

/// A buoyant view drawn whole into a picture of its own size: a list row,
/// rendered into the list layer's ring (as Slint's offscreen row windows
/// were, through the same line sink: backdrop, the view, the dimming).
pub struct OffscreenScene<S, V: View<Color, S>, F> {
    scene: core::cell::RefCell<Scene<S, V, F>>,
    width: u32,
    height: u32,
    start: Instant,
}

impl<S, V, F> OffscreenScene<S, V, F>
where
    S: 'static,
    V: View<Color, S>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&S) -> V,
{
    pub fn new(state: S, view: F, width: u32, height: u32) -> Self {
        Self {
            scene: core::cell::RefCell::new(Scene::with_size(state, view, width, height)),
            width,
            height,
            start: Instant::now(),
        }
    }

    /// Changes what the next render shows.
    pub fn update(&self, f: &dyn Fn(&mut S)) {
        f(&mut self.scene.borrow_mut().state_mut());
    }
}

/// What a list's rows need of their [`OffscreenScene`], its view's types
/// left out: changing the state it draws next.
pub trait SceneState<S> {
    fn update(&self, f: &dyn Fn(&mut S));
}

impl<S, V, F> SceneState<S> for OffscreenScene<S, V, F>
where
    S: 'static,
    V: View<Color, S>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&S) -> V,
{
    fn update(&self, f: &dyn Fn(&mut S)) {
        OffscreenScene::update(self, f);
    }
}

impl<S, V, F> super::screen::Offscreen for OffscreenScene<S, V, F>
where
    S: 'static,
    V: View<Color, S>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&S) -> V,
{
    fn render(&self, rot: &mut PpaRotator, target: Target) {
        let mut scene = self.scene.borrow_mut();
        let now = Duration::from_micros(self.start.elapsed().as_micros());
        scene.record(now, &mut Region::default());
        let w = self.width as usize;
        rot.begin(target);
        for y in 0..self.height as usize {
            let px = rot.line(y, 0..w);
            backdrop::fill(y, 0..w, px);
            raster::render_span(scene.list(), y as i32, 0, px);
            dim::apply(px, 0, y);
        }
        rot.finish();
    }
}
