//! Vertical gradients (the clock's sky), drawn by one custom operation
//! ([`crate::custom::Custom`]) as Slint's software renderer draws a
//! `@linear-gradient(180deg, …)`: one colour per line, dithered to RGB565
//! when opaque (Wakey's patch to Slint), blended when not.
//!
//! [`intern`] gives a gradient its id: the same stops get the same id (a
//! view rebuilt every second does not repaint its sky), new stops a new one
//! (the sky changed: its area is repainted). The last few are kept.

use crate::color::Color;
use crate::custom::{Custom, GRADIENT, INDEX};
use std::cell::RefCell;
use std::rc::Rc;

/// Colours at positions from 0 (top) to 1 (bottom), in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub stops: Vec<(f32, Color)>,
}

impl Gradient {
    /// `colors` evenly spread from top to bottom.
    pub fn even(colors: &[Color]) -> Self {
        let last = colors.len().saturating_sub(1).max(1) as f32;
        Self {
            stops: colors
                .iter()
                .enumerate()
                .map(|(i, &c)| (i as f32 / last, c))
                .collect(),
        }
    }

    /// No stop lets anything under it show.
    pub fn opaque(&self) -> bool {
        self.stops.iter().all(|(_, c)| c.a == 255)
    }
}

/// How many gradients are kept: the display list shows one, the previous
/// frame's may be another, and a fade makes one a frame.
const KEPT: usize = 4;

#[derive(Default)]
struct Registry {
    /// Newest last.
    kept: Vec<(u32, Rc<Gradient>)>,
    next: u32,
}

thread_local! {
    static GRADIENTS: RefCell<Registry> = RefCell::new(Registry::default());
}

/// The id of `gradient`: the one it had if it is still kept, else a new one.
pub fn intern(gradient: &Gradient) -> u32 {
    GRADIENTS.with(|r| {
        let mut r = r.borrow_mut();
        if let Some((id, _)) = r.kept.iter().find(|(_, g)| **g == *gradient) {
            return *id;
        }
        r.next = r.next.wrapping_add(1) & INDEX;
        let id = GRADIENT | r.next;
        if r.kept.len() == KEPT {
            r.kept.remove(0);
        }
        r.kept.push((id, Rc::new(gradient.clone())));
        id
    })
}

/// The gradient with custom id `id`, if it is one still kept.
pub fn get(id: u32) -> Option<Rc<Gradient>> {
    if id & !INDEX != GRADIENT {
        return None;
    }
    GRADIENTS.with(|r| {
        r.borrow()
            .kept
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, g)| g.clone())
    })
}

/// `gradient` as a view, as large as it is offered.
pub fn view(gradient: &Gradient) -> Custom {
    Custom::flexible(intern(gradient))
}
