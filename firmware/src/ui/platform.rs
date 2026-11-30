//! Slint on the Tab5: the `Platform`, its windows, and rendering a window
//! through the PPA into any portrait picture; the [`Screen`] and
//! [`Offscreen`] the rest of the UI uses.
//!
//! Slint renders unrotated landscape lines into small strips in internal
//! RAM ([`PpaLines`]); the PPA rotates each strip into the target picture
//! (`display::ppa`). Components get their window in the order they are
//! created: first the full-screen main window ([`init`]), then any
//! offscreen windows ([`offscreen_window`]) rendered on demand (list rows).

use super::input::{Phase, TouchEvent};
use super::screen::{Offscreen, Rendered, Screen};
use super::{UI_HEIGHT, UI_WIDTH, dim};
use crate::display::ppa::{PpaRotator, Target};
use core::ops::Range;
use embassy_time::Instant;
use slint::PlatformError;
use slint::platform::software_renderer::{
    LineBufferProvider, MinimalSoftwareWindow, RenderingRotation, RepaintBufferType, Rgb565Pixel,
};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

thread_local! {
    /// Windows handed out, in order, to the next components created.
    static PENDING: RefCell<VecDeque<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(VecDeque::new()) };
}

/// The Slint platform: hands out the prepared windows and tells the time.
struct TabPlatform {
    start: Instant,
}

impl Platform for TabPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        PENDING
            .with(|p| p.borrow_mut().pop_front())
            .map(|w| w as Rc<dyn WindowAdapter>)
            .ok_or_else(|| PlatformError::Other("no window prepared for this component".into()))
    }

    fn duration_since_start(&self) -> core::time::Duration {
        core::time::Duration::from_micros(self.start.elapsed().as_micros())
    }

    fn debug_log(&self, arguments: core::fmt::Arguments) {
        log::info!("slint: {arguments}");
    }
}

/// Installs the platform and prepares the main (full-screen) window, which
/// the next component created will use. Call once, first. The window
/// repaints only what changed in the last two frames
/// (`RepaintBufferType::SwappedBuffers`), matching the two frame buffers.
pub fn init() -> SlintScreen {
    slint::platform::set_platform(Box::new(TabPlatform {
        start: Instant::now(),
    }))
    .expect("Slint platform already set");
    SlintScreen {
        window: prepare_window(RepaintBufferType::SwappedBuffers, UI_WIDTH, UI_HEIGHT),
    }
}

/// The main Slint window as the render loop's [`Screen`].
pub struct SlintScreen {
    window: Rc<MinimalSoftwareWindow>,
}

impl Screen for SlintScreen {
    fn pointer(&mut self, ev: &TouchEvent) {
        let position = slint::LogicalPosition::new(ev.x, ev.y);
        let button = PointerEventButton::Left;
        let w = &self.window;
        match ev.phase {
            Phase::Down => w.dispatch_event(WindowEvent::PointerPressed { position, button }),
            Phase::Move => w.dispatch_event(WindowEvent::PointerMoved { position }),
            Phase::Up => {
                w.dispatch_event(WindowEvent::PointerReleased { position, button });
                w.dispatch_event(WindowEvent::PointerExited);
            }
        }
    }

    /// The pointer leaves the window: a pressed touch area gets
    /// `PointerEventKind.cancel`.
    fn cancel(&mut self) {
        self.window.dispatch_event(WindowEvent::PointerExited);
    }

    fn update(&mut self) {
        slint::platform::update_timers_and_animations();
    }

    fn animating(&self) -> bool {
        self.window.has_active_animations()
    }

    fn next_timer(&self) -> Option<core::time::Duration> {
        slint::platform::duration_until_next_timer_update()
    }

    fn request_redraw(&mut self) {
        self.window.request_redraw();
    }

    fn render(
        &mut self,
        rot: &mut PpaRotator,
        target: Target,
        all: bool,
        poll: &mut dyn FnMut(),
    ) -> Option<Rendered> {
        let mut rendered = None;
        self.window.draw_if_needed(|renderer| {
            // Both buffers blank (after waking): repaint all of each once.
            renderer.set_repaint_buffer_type(if all {
                RepaintBufferType::NewBuffer
            } else {
                RepaintBufferType::SwappedBuffers
            });
            renderer.set_rendering_rotation(RenderingRotation::NoRotation);
            rot.begin(target);
            let region = renderer.render_by_line(PpaLines {
                rot: &mut *rot,
                poll,
            });
            rot.finish();
            let mut r = Rendered::default();
            let (o, size) = (region.bounding_box_origin(), region.bounding_box_size());
            if size.width > 0 && size.height > 0 {
                r.bounds = Some((o.x, o.y, size.width, size.height));
            }
            for (p, s) in region.iter() {
                let _ = r.rects.push((p.x, p.y, s.width, s.height));
            }
            rendered = Some(r);
        });
        rendered
    }
}

impl Offscreen for MinimalSoftwareWindow {
    fn render(&self, rot: &mut PpaRotator, target: Target) {
        render_offscreen(self, rot, target);
    }
}

/// Prepares an offscreen window of `width × height` landscape pixels for
/// the next component created. Render it with [`render_offscreen`].
pub fn offscreen_window(width: u32, height: u32) -> Rc<MinimalSoftwareWindow> {
    prepare_window(RepaintBufferType::NewBuffer, width, height)
}

/// A window of `width × height` pixels for the next component created.
fn prepare_window(
    repaint: RepaintBufferType,
    width: u32,
    height: u32,
) -> Rc<MinimalSoftwareWindow> {
    let window = MinimalSoftwareWindow::new(repaint);
    window.set_size(slint::PhysicalSize::new(width, height));
    PENDING.with(|p| p.borrow_mut().push_back(window.clone()));
    window
}

/// Renders all of an offscreen window into `target` and waits until the PPA
/// has written it.
pub fn render_offscreen(window: &MinimalSoftwareWindow, rot: &mut PpaRotator, target: Target) {
    window.request_redraw();
    rot.begin(target);
    window.draw_if_needed(|renderer| {
        renderer.set_rendering_rotation(RenderingRotation::NoRotation);
        renderer.render_by_line(PpaLines {
            rot: &mut *rot,
            poll: &mut || {},
        });
    });
    rot.finish();
}

/// Slint line output → PPA strips, calling `poll` before each line.
struct PpaLines<'a> {
    rot: &'a mut PpaRotator,
    poll: &'a mut dyn FnMut(),
}

impl LineBufferProvider for PpaLines<'_> {
    type TargetPixel = Rgb565Pixel;

    fn process_line(
        &mut self,
        line: usize,
        range: Range<usize>,
        render_fn: impl FnOnce(&mut [Self::TargetPixel]),
    ) {
        (self.poll)();
        let x0 = range.start;
        let px = self.rot.line(line, range.clone());
        // The picture behind the UI, if one is shown (Slint leaves the line
        // as it is where the window's background is transparent).
        super::backdrop::fill(line, range, px);
        // SAFETY: Rgb565Pixel is #[repr(transparent)] over u16.
        render_fn(unsafe { core::slice::from_raw_parts_mut(px.as_mut_ptr().cast(), px.len()) });
        dim::apply(px, x0, line);
    }
}
