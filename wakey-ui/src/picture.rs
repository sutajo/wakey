//! Pictures: pixels the app makes (photo thumbnails, album covers, the
//! TIDAL QR code, the list's corner caps), drawn 1:1 by one custom
//! operation ([`crate::custom::Custom`]) so they never pass through buoyant.
//!
//! [`insert`] puts a picture into this thread's registry (the UI thread's)
//! and returns its id; every insert gets a new id, so a view showing a
//! new picture records a new operation and its area is repainted.
//! [`remove`] frees it.

use crate::custom::{Custom, INDEX, PICTURE};
use std::cell::RefCell;
use std::rc::Rc;

/// A picture's pixels, row by row.
#[derive(Debug)]
pub enum Pixels {
    /// Opaque, the panel's format.
    Rgb565(Box<[u16]>),
    /// With alpha, premultiplied (r, g, b, a): antialiased edges.
    Rgba8Premultiplied(Box<[[u8; 4]]>),
}

#[derive(Debug)]
pub struct Picture {
    pub width: u16,
    pub height: u16,
    pub pixels: Pixels,
}

impl Picture {
    /// An opaque picture; `pixels` has `width × height` entries.
    pub fn rgb565(width: u16, height: u16, pixels: Box<[u16]>) -> Self {
        assert_eq!(pixels.len(), usize::from(width) * usize::from(height));
        Self {
            width,
            height,
            pixels: Pixels::Rgb565(pixels),
        }
    }

    /// A picture with alpha; `pixels` has `width × height` entries.
    pub fn rgba8_premultiplied(width: u16, height: u16, pixels: Box<[[u8; 4]]>) -> Self {
        assert_eq!(pixels.len(), usize::from(width) * usize::from(height));
        Self {
            width,
            height,
            pixels: Pixels::Rgba8Premultiplied(pixels),
        }
    }
}

/// Bits of an id that number the slot; the rest of [`INDEX`] counts the
/// slot's uses, so an id is not given out twice in a long while.
const SLOT_BITS: u32 = 12;
const SLOT_MASK: u32 = (1 << SLOT_BITS) - 1;

#[derive(Default)]
struct Registry {
    slots: Vec<Option<(u32, Rc<Picture>)>>,
    uses: u32,
}

thread_local! {
    static PICTURES: RefCell<Registry> = RefCell::new(Registry::default());
}

/// A picture's id, for [`view`]; from [`insert`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PictureId(u32);

impl PictureId {
    /// The id [`Custom`] carries.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// Registers `picture`, returning a new id.
pub fn insert(picture: Picture) -> PictureId {
    PICTURES.with(|r| {
        let mut r = r.borrow_mut();
        let slot = r.slots.iter().position(Option::is_none).unwrap_or_else(|| {
            r.slots.push(None);
            r.slots.len() - 1
        });
        assert!(slot as u32 <= SLOT_MASK, "more than 4096 pictures at once");
        r.uses = r.uses.wrapping_add(1) & (INDEX >> SLOT_BITS);
        let id = PICTURE | r.uses << SLOT_BITS | slot as u32;
        r.slots[slot] = Some((id, Rc::new(picture)));
        PictureId(id)
    })
}

/// Frees `id`'s picture (a view still showing it draws nothing).
pub fn remove(id: PictureId) {
    PICTURES.with(|r| {
        let mut r = r.borrow_mut();
        let slot = (id.0 & SLOT_MASK) as usize;
        if r.slots
            .get(slot)
            .and_then(|s| s.as_ref())
            .is_some_and(|(i, _)| *i == id.0)
        {
            r.slots[slot] = None;
        }
    });
}

/// The picture with custom id `id`, if it is a registered picture.
pub fn get(id: u32) -> Option<Rc<Picture>> {
    if id & !INDEX != PICTURE {
        return None;
    }
    PICTURES.with(|r| {
        let r = r.borrow();
        let (i, pic) = r.slots.get((id & SLOT_MASK) as usize)?.as_ref()?;
        (*i == id).then(|| pic.clone())
    })
}

/// The picture as a view, its own size (nothing if `id` is gone).
pub fn view(id: PictureId) -> Custom {
    let (w, h) = get(id.0).map_or((0, 0), |p| (u32::from(p.width), u32::from(p.height)));
    Custom::new(id.0, w, h)
}
