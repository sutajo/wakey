//! The UI framework behind one interface: what the render loop, the page
//! slides and the list layer need of it, so they do not depend on which one
//! draws. Slint implements it ([`super::platform`]); buoyant (`wakey-ui`)
//! is to replace it page by page (`feat/buoyant-ui`).

use super::input::TouchEvent;
use crate::display::ppa::{PpaRotator, Target};
use core::time::Duration;

/// A landscape rectangle: x, y, width, height.
pub type Area = (i32, i32, u32, u32);

/// The most rectangles a render reports (the dirty region's limit).
pub const MAX_RECTS: usize = 16;

/// What a render repainted.
#[derive(Debug, Default)]
pub struct Rendered {
    /// The repainted area's bounding box; `None` when the render repainted
    /// nothing (the buffers must flip all the same).
    pub bounds: Option<Area>,
    /// The repainted rectangles, for the slow-frame log.
    pub rects: heapless::Vec<Area, MAX_RECTS>,
}

/// The full-screen UI.
pub trait Screen {
    /// A touch event, in landscape coordinates.
    fn pointer(&mut self, ev: &TouchEvent);
    /// The touch so far is cancelled: a pressed control lets go without
    /// acting (the list layer took the touch over, or the page changes).
    fn cancel(&mut self);
    /// Runs the timers that are due and advances the animations to now.
    fn update(&mut self);
    /// True while something animates: render again next frame.
    fn animating(&self) -> bool;
    /// Time until the next timer is due, if one is running.
    fn next_timer(&self) -> Option<Duration>;
    /// Render at the next [`render`](Self::render) even if nothing changed.
    fn request_redraw(&mut self);
    /// Renders into `target` (a frame buffer or a picture), line by line
    /// through `rot`, calling `poll` before each line (the slides drive
    /// their DMA from it). Repaints what changed since `target` was last
    /// drawn (the two frame buffers alternate), or everything with `all`.
    /// `None` when there was nothing to render.
    fn render(
        &mut self,
        rot: &mut PpaRotator,
        target: Target,
        all: bool,
        poll: &mut dyn FnMut(),
    ) -> Option<Rendered>;
}

/// A component drawn whole into a picture on demand: a list's row, in its
/// own offscreen window.
pub trait Offscreen {
    /// Draws all of it into `target` and waits until the PPA has written it.
    fn render(&self, rot: &mut PpaRotator, target: Target);
}
