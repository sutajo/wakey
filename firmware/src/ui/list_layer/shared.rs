//! Several list layers on one set of buffers, and the backdrop.

use super::{Buffers, ListLayer, ListSource};
use crate::display::ppa::{PpaRotator, Target};
use crate::ui::backdrop;
use crate::ui::input::TouchEvent;
use crate::ui::render_loop::{FrameHook, Route};
use core::ops::Range;
use std::rc::Rc;

/// A list layer as [`SharedLayers`] handles it, whatever its rows.
pub trait SharedLayer: FrameHook {
    /// The list's page is on screen.
    fn is_shown(&self) -> bool;
    /// Another user drew into the buffers: everything is rendered again.
    fn invalidate(&mut self);
    fn buffers(&self) -> Rc<Buffers>;
}

impl<S: ListSource> SharedLayer for ListLayer<S> {
    fn is_shown(&self) -> bool {
        ListLayer::is_shown(self)
    }

    fn invalidate(&mut self) {
        ListLayer::invalidate(self);
    }

    fn buffers(&self) -> Rc<Buffers> {
        ListLayer::buffers(self)
    }
}

/// List layers whose pages are never on screen together, sharing one set
/// of buffers ([`ListLayer::new_in`]): the one shown owns them (with none
/// shown, the first, so its rows are ready when its page opens). A new
/// owner renders its rows again.
///
/// With no list shown, the ring is lent to the backdrop while it wants a
/// picture (the clock face's photos); a list's page takes it back.
pub struct SharedLayers {
    layers: Vec<Box<dyn SharedLayer>>,
    /// The layer that owns the buffers.
    owner: usize,
    /// The ring is the backdrop's.
    lent: bool,
    /// A layer still draws (one whose page went away mid-scroll): the ring
    /// is not lent yet.
    busy: bool,
}

impl SharedLayers {
    /// `layers` share the first one's buffers.
    pub fn new(layers: Vec<Box<dyn SharedLayer>>) -> Self {
        let (buf, pixels) = layers[0].buffers().ring_memory();
        backdrop::register_ring(buf, pixels);
        Self {
            layers,
            owner: 0,
            lent: false,
            busy: false,
        }
    }

    /// Hands the buffers to the layer shown (else the first), or the ring
    /// to the backdrop.
    fn claim(&mut self) {
        // The app may have taken it itself (`backdrop::take_now`).
        if backdrop::lent() && !self.lent {
            self.lent = true;
        }
        let shown = self.layers.iter().position(|l| l.is_shown());
        let lend = shown.is_none() && backdrop::wanted() && (self.lent || !self.busy);
        let owner = shown.unwrap_or(0);
        if lend != self.lent {
            self.lent = lend;
            if lend {
                let (buf, pixels) = self.layers[0].buffers().ring_memory();
                backdrop::lend(buf, pixels);
            } else {
                backdrop::reclaim();
                // Its rows are gone: rendered again by whoever owns it now.
                self.owner = owner;
                self.layers[owner].invalidate();
                return;
            }
        }
        if lend {
            return;
        }
        if owner != self.owner {
            self.owner = owner;
            self.layers[owner].invalidate();
        }
    }

    fn owner(&mut self) -> &mut dyn SharedLayer {
        self.layers[self.owner].as_mut()
    }
}

impl FrameHook for SharedLayers {
    fn active(&mut self) -> bool {
        // All of them: one whose page went away mid-scroll hands back.
        let active: Vec<bool> = self.layers.iter_mut().map(|l| l.active()).collect();
        self.busy = active.iter().any(|&a| a);
        self.claim();
        !self.lent && active[self.owner]
    }

    fn pointer(&mut self, ev: &TouchEvent) -> Route {
        self.claim();
        if self.lent {
            return Route::Screen;
        }
        self.owner().pointer(ev)
    }

    fn start(&mut self, fb: Target, rot: &mut PpaRotator) {
        self.owner().start(fb, rot);
    }

    fn repeat(&mut self, fb: Target, rot: &mut PpaRotator) {
        self.owner().repeat(fb, rot);
    }

    fn finish(&mut self, rot: &mut PpaRotator) {
        self.owner().finish(rot);
    }

    fn overlaps(&mut self, x: Range<usize>, y: Range<usize>) -> bool {
        !self.lent && self.owner().overlaps(x, y)
    }

    fn idle_work(&mut self, rot: &mut PpaRotator) -> bool {
        self.claim();
        if self.lent {
            return backdrop::idle_work();
        }
        self.owner().idle_work(rot)
    }
}
