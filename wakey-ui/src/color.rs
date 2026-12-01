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

    /// At opacity `alpha` (0–1), as Slint's `with-alpha()`: rounded as Slint
    /// rounds ([`quantize`]).
    #[must_use]
    pub fn with_opacity(self, alpha: f32) -> Self {
        self.with_alpha(quantize(alpha.clamp(0.0, 1.0)))
    }

    /// The colour as the panel's RGB565.
    pub const fn rgb565(self) -> u16 {
        (self.r as u16 >> 3) << 11 | (self.g as u16 >> 2) << 5 | self.b as u16 >> 3
    }

    /// Brighter: the HSV value × (1 + `factor`), as Slint's `brighter()`.
    #[must_use]
    pub fn brighter(self, factor: f32) -> Self {
        self.scale_value(1.0 + factor)
    }

    /// Darker: the HSV value ÷ (1 + `factor`), as Slint's `darker()`.
    #[must_use]
    pub fn darker(self, factor: f32) -> Self {
        self.scale_value(1.0 / (1.0 + factor))
    }

    /// Through HSV and back, as `i-slint-core`'s `HsvaColor` conversions
    /// (same rounding), so colours match Slint's to the bit.
    fn scale_value(self, by: f32) -> Self {
        let unq = |v: u8| f32::from(v) / 255.0;
        let q = |v: f32| quantize(v.clamp(0.0, 1.0));
        let (r, g, b) = (unq(self.r), unq(self.g), unq(self.b));
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let chroma = max - min;
        #[allow(clippy::float_cmp)] // `max` is one of them
        let hue = (60.0
            * if chroma == 0.0 {
                0.0
            } else if max == r {
                ((g - b) / chroma) % 6.0
            } else if max == g {
                2.0 + (b - r) / chroma
            } else {
                4.0 + (r - g) / chroma
            })
        .rem_euclid(360.0);
        let saturation = if max == 0.0 { 0.0 } else { chroma / max };
        let value = max * by;

        let chroma = saturation * value;
        let x = chroma * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
        let (r, g, b) = match (hue / 60.0) as usize {
            0 => (chroma, x, 0.0),
            1 => (x, chroma, 0.0),
            2 => (0.0, chroma, x),
            3 => (0.0, x, chroma),
            4 => (x, 0.0, chroma),
            5 => (chroma, 0.0, x),
            _ => (0.0, 0.0, 0.0),
        };
        let m = value - chroma;
        Self {
            r: q(r + m),
            g: q(g + m),
            b: q(b + m),
            a: self.a,
        }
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

/// 0–1 to 0–255 as `i-slint-core`'s colour conversion does: up only past
/// a half (178.5 is 178; `f32::round` would make it 179).
pub const fn quantize(value: f32) -> u8 {
    let mut v = value * 255.0;
    if v % 1.0 > 0.5 {
        v += 0.5;
    }
    v as u8
}
