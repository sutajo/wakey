//! The screen's colours, as `firmware/ui/wakey/theme.slint`'s `Theme`.

use crate::color::Color;

pub const BACKGROUND: Color = Color::hex(0x0b0e12);
/// Cards and list rows.
pub const CARD: Color = Color::hex(0x12171d);
pub const SURFACE: Color = Color::hex(0x1c232b);
pub const SURFACE_PRESSED: Color = Color::hex(0x2a333d);
pub const OUTLINE: Color = Color::hex(0x3a4450);
pub const TEXT: Color = Color::hex(0xf0f4f8);
pub const TEXT_DIM: Color = Color::hex(0x8899aa);
pub const TEXT_FAINT: Color = Color::hex(0x4a5560);
pub const ACCENT: Color = Color::hex(0xffb347);
pub const ACCENT_DARK: Color = Color::hex(0x7a4a2a);
/// A selected list row: warm, about halfway between [`CARD`] and the
/// progress bar ([`ACCENT_DARK`]) in brightness, so both read in one row.
pub const SELECTED: Color = Color::hex(0x3a2a1e);
pub const DANGER: Color = Color::hex(0x8a2f2a);
pub const WARN: Color = Color::hex(0xb08a3a);
pub const ERROR: Color = Color::hex(0xb0574a);

#[cfg(test)]
mod tests {
    use super::*;

    /// Slint's formula (`i-slint-core` `Color::brighter`/`darker`) worked
    /// out by hand for these colours; ui-preview's page diffs check it
    /// against Slint itself.
    #[test]
    fn darker_and_brighter_as_slint() {
        assert_eq!(ACCENT.darker(0.3), Color::hex(0xc48a37));
        assert_eq!(SURFACE.brighter(0.2), Color::hex(0x222a34));
        assert_eq!(Color::BLACK.brighter(1.0), Color::BLACK);
        assert_eq!(Color::WHITE.darker(0.0), Color::WHITE);
    }
}
