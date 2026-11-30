//! Colours: 8-bit RGB with alpha, drawn as RGB565.

use buoyant::color::AlphaColor;
use buoyant::primitives::Interpolate;

/// An sRGB colour with alpha (255 opaque), the views' colour type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    pub const BLACK: Self = Self::rgb(0, 0, 0);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// `0xRRGGBB`, opaque.
    pub const fn hex(rgb: u32) -> Self {
        Self::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    #[must_use]
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// The colour as the panel's RGB565.
    pub const fn rgb565(self) -> u16 {
        (self.r as u16 >> 3) << 11 | (self.g as u16 >> 2) << 5 | self.b as u16 >> 3
    }
}

/// `from` + (`to` − `from`) × `amount` / 255.
fn lerp(from: u8, to: u8, amount: u8) -> u8 {
    let (from, to, amount) = (i32::from(from), i32::from(to), i32::from(amount));
    (from + (to - from) * amount / 255) as u8
}

impl Interpolate for Color {
    fn interpolate(from: Self, to: Self, amount: u8) -> Self {
        Self {
            r: lerp(from.r, to.r, amount),
            g: lerp(from.g, to.g, amount),
            b: lerp(from.b, to.b, amount),
            a: lerp(from.a, to.a, amount),
        }
    }
}

impl AlphaColor for Color {
    fn alpha(&self) -> u8 {
        self.a
    }
}
