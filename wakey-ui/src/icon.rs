//! Icons: pre-rendered coverage maps (`build.rs`), drawn tinted with the
//! foreground colour, like glyphs.

use crate::custom::{Custom, ICON};

/// The icons there are (`build.rs` has their paths).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconKind {
    Back,
    Forward,
    Check,
    Play,
    Stop,
    Shuffle,
    Backspace,
    Shift,
    Plus,
    FadeIn,
    Alarm,
    NoSpeaker,
    NoNetwork,
    Cross,
    Trash,
    Photo,
    Settings,
}

/// One pre-rendered icon: `size × size` bytes of coverage from `offset` in
/// [`ICON_COVERAGE`].
#[derive(Debug)]
pub struct IconMap {
    pub kind: IconKind,
    pub size: u16,
    pub weight_x10: u16,
    pub offset: u32,
}

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// The line weight icons have unless a view asks for another, × 10 (3.2 px).
pub const WEIGHT: u16 = 32;

/// `kind` at `size` px with lines `weight_x10` / 10 px wide, as a view: a
/// `size × size` box, drawn in the foreground colour. Draws nothing, and
/// says so in debug builds, if that size and weight were not pre-rendered
/// (`ICON_RENDERS` in `build.rs`).
pub fn icon_weighted(kind: IconKind, size: u16, weight_x10: u16) -> Custom {
    let index = ICON_MAPS
        .iter()
        .position(|m| m.kind == kind && m.size == size && m.weight_x10 == weight_x10);
    debug_assert!(
        index.is_some(),
        "icon {kind:?} at {size} px, weight {weight_x10}: add it to ICON_RENDERS"
    );
    Custom::new(
        index.map_or(u32::MAX, |i| ICON | i as u32),
        u32::from(size),
        u32::from(size),
    )
}

/// `kind` at `size` px with the usual line weight.
pub fn icon(kind: IconKind, size: u16) -> Custom {
    icon_weighted(kind, size, WEIGHT)
}

/// The coverage of the icon a [`Custom`] id names, and its side.
pub fn coverage(id: u32) -> Option<(&'static [u8], usize)> {
    if id & !crate::custom::INDEX != ICON {
        return None;
    }
    let map = ICON_MAPS.get((id & crate::custom::INDEX) as usize)?;
    let side = usize::from(map.size);
    let start = map.offset as usize;
    Some((&ICON_COVERAGE[start..start + side * side], side))
}
