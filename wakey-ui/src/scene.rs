//! A page on buoyant, frame by frame: rebuilt from its state, recorded
//! ([`crate::Recorder`]) and compared with the previous frame
//! ([`crate::damage`]) for what to repaint; touches go to its views.

use crate::color::Color;
use crate::damage::{self, Region};
use crate::recorder::{DisplayList, Recorder, Rect};
use buoyant::app::{App, Harness as _, Tracked};
use buoyant::focus::DefaultFocus;
use buoyant::primitives::Size;
use buoyant::render::AnimatedJoin;
use buoyant::view::prelude::*;
use core::time::Duration;
pub use embedded_touch::Phase;
use embedded_touch::{Tool, Touch, TouchPoint};

/// The screen, landscape.
pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;

/// A page on buoyant, recorded frame by frame.
pub struct Scene<S, V: ViewLayout<S>, F> {
    app: App<V, S, F>,
    /// What it covers: the screen, or a list row drawn offscreen.
    size: Size,
    lists: [DisplayList; 2],
    /// Index of the last recorded frame in `lists`.
    current: usize,
    /// The previous frame's damage: with two frame buffers, the buffer
    /// drawn now last saw the screen two frames ago.
    previous: Region,
    animating: bool,
    first: bool,
}

impl<S, V, F> Scene<S, V, F>
where
    S: 'static,
    V: View<Color, S>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&S) -> V,
{
    pub fn new(state: S, view: F) -> Self {
        Self::with_size(state, view, WIDTH, HEIGHT)
    }

    /// A scene of `width × height` (a list row, drawn offscreen).
    pub fn with_size(state: S, view: F, width: u32, height: u32) -> Self {
        Self {
            app: App::new(state, Size::new(width, height), view),
            size: Size::new(width, height),
            lists: [DisplayList::default(), DisplayList::default()],
            current: 0,
            previous: Region::default(),
            animating: false,
            first: true,
        }
    }

    /// The state; changing it through the returned value rebuilds the view.
    pub fn state_mut(&mut self) -> Tracked<'_, S> {
        self.app.state_mut()
    }

    /// Lays the view out again (what a state change costs before drawing).
    pub fn rebuild(&mut self) {
        self.app.force_rebuild();
    }

    /// True while an animation runs (the last frame recorded one).
    pub fn animating(&self) -> bool {
        self.animating
    }

    /// Whether the next frame may differ from the last one.
    pub fn needs_frame(&mut self) -> bool {
        self.first || self.animating || self.app.should_redraw()
    }

    /// Records the frame at `time` into the next display list and adds to
    /// `region` what to repaint: what changed since the last frame, and
    /// what changed in the frame before (two buffers).
    pub fn record(&mut self, time: Duration, region: &mut Region) {
        self.app.set_time(time);
        let next = 1 - self.current;
        self.lists[next].clear();
        let mut recorder = Recorder::new(&mut self.lists[next], self.size);
        self.app.render_animated(&mut recorder, &crate::theme::TEXT);
        self.animating = recorder.animating();

        let mut changed = Region::default();
        if self.first {
            changed.add(Rect::new(
                0,
                0,
                self.size.width as i32,
                self.size.height as i32,
            ));
            self.first = false;
        } else {
            damage::diff(&self.lists[self.current], &self.lists[next], &mut changed);
        }
        region.add_region(&changed);
        region.add_region(&self.previous);
        self.previous = changed;
        self.current = next;
    }

    /// The app time touches see (until the next frame sets its own).
    pub fn set_time(&mut self, time: Duration) {
        self.app.set_time(time);
    }

    /// A touch at (`x`, `y`) (one finger: id 0) to the views.
    pub fn touch(&mut self, phase: Phase, x: i32, y: i32) {
        let touch = Touch::new(0, TouchPoint::new(x, y), phase, Tool::Finger);
        self.app.send_touch(&touch);
    }

    /// The state, as it is.
    pub fn state(&self) -> &S {
        self.app.state()
    }

    /// The last recorded frame.
    pub fn list(&self) -> &DisplayList {
        &self.lists[self.current]
    }
}
