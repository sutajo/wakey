//! Drawing a recorded frame line by line into RGB565.
//!
//! [`render_span`] draws every operation that touches one span of one line,
//! back to front, over what the line holds already (the backdrop, or the
//! sky): what the firmware's PPA path asks for, one line at a time.
//!
//! The pixel arithmetic is Slint's software renderer's
//! (`firmware/vendor/i-slint-renderer-software`, `draw_functions.rs`: the
//! RGB565 blend, `draw_rounded_rectangle_line`, the glyph fast path), so a
//! page drawn here has Slint's pixels and the two can be compared pixel by
//! pixel while pages move over.

use crate::color::Color;
use crate::font::FONTS;
use crate::picture::{Picture, Pixels};
use crate::recorder::{DisplayList, Kind, Op, Rect};

const R_MASK: u16 = 0xF800;
const G_MASK: u16 = 0x07E0;
const B_MASK: u16 = 0x001F;

/// A colour with its channels multiplied by its alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pm {
    r: u8,
    g: u8,
    b: u8,
    a: u8,
}

impl Pm {
    fn of(c: Color) -> Self {
        let a = u16::from(c.a);
        Self {
            r: (u16::from(c.r) * a / 255) as u8,
            g: (u16::from(c.g) * a / 255) as u8,
            b: (u16::from(c.b) * a / 255) as u8,
            a: c.a,
        }
    }

    /// The colour at `cov` / 255 of its strength.
    fn scaled(self, cov: u32) -> Self {
        Self {
            r: (u32::from(self.r) * cov / 255) as u8,
            g: (u32::from(self.g) * cov / 255) as u8,
            b: (u32::from(self.b) * cov / 255) as u8,
            a: (u32::from(self.a) * cov / 255) as u8,
        }
    }
}

#[inline]
fn from_rgb(r: u8, g: u8, b: u8) -> u16 {
    (u16::from(r) & 0b1111_1000) << 8 | (u16::from(g) & 0b1111_1100) << 3 | u16::from(b) >> 3
}

/// Slint's `Rgb565Pixel::blend`: the pixel × (255 − α) in 32 steps, plus
/// the premultiplied colour, all channels in one multiply.
#[inline]
fn blend(p: &mut u16, c: Pm) {
    let a = u32::from(u8::MAX - c.a);
    let a = (a + 4) >> 3;
    // 00000ggg_ggg00000_rrrrr000_000bbbbb
    let expanded = u32::from(*p & (R_MASK | B_MASK)) | u32::from(*p & G_MASK) << 16;
    // gggggggg_000rrrrr_rrr000bb_bbbbbb00
    let c = u32::from(c.r) << 13 | u32::from(c.g) << 24 | u32::from(c.b) << 2;
    // gggggg00_000rrrrr_000000bb_bbb00000
    let c = c & 0b11111100_00011111_00000011_11100000;
    let res = expanded * a + c;
    *p = ((res >> 21) as u16 & G_MASK) | ((res >> 5) as u16 & (R_MASK | B_MASK));
}

#[inline]
fn blend_slice(px: &mut [u16], c: Pm) {
    if c.a == u8::MAX {
        px.fill(from_rgb(c.r, c.g, c.b));
    } else {
        for p in px {
            blend(p, c);
        }
    }
}

/// From `c1` (`a` = 0) to `c2` (`a` = 255), premultiplied.
fn interpolate_color(a: u32, c1: Pm, c2: Pm) -> Pm {
    let b = 255 - a;
    let m = a * u32::from(c2.a) + b * u32::from(c1.a);
    if m == 0 {
        return Pm::default();
    }
    Pm {
        a: (m / 255) as u8,
        r: ((b * u32::from(c1.r) + a * u32::from(c2.r)) / 255) as u8,
        g: ((b * u32::from(c1.g) + a * u32::from(c2.g)) / 255) as u8,
        b: ((b * u32::from(c1.b) + a * u32::from(c2.b)) / 255) as u8,
    }
}

/// Blends rows of coverage `src` (0–255) tinted `color` over `dst`, as
/// Slint's glyph fast path (alpha maps 1:1).
#[inline]
fn coverage_row(dst: &mut [u16], src: &[u8], color: Color) {
    let opaque = from_rgb(color.r, color.g, color.b);
    for (p, &a) in dst.iter_mut().zip(src) {
        if a == 0 {
            continue;
        }
        let a = if color.a == 0xff {
            a
        } else {
            (u16::from(a) * u16::from(color.a) / 255) as u8
        };
        if a == 0xff {
            *p = opaque;
        } else {
            blend(p, Pm::of(color.with_alpha(a)));
        }
    }
}

/// A rounded rectangle on its way to [`rounded_rectangle_line`]: Slint's
/// `scene::RoundedRectangle`.
struct RoundedRect {
    /// Top left, top right, bottom right, bottom left.
    radii: [i32; 4],
    width: i32,
    border: Pm,
    inner: Pm,
    /// How much of the rectangle is clipped away on each side.
    left_clip: i32,
    right_clip: i32,
    top_clip: i32,
    bottom_clip: i32,
}

/// An integer × 16 (Slint's `Shifted`: multiplication and square root act on
/// the shifted value).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct S(u32);

impl S {
    const ONE: Self = Self(1 << 4);
    const ZERO: Self = Self(0);

    fn new(v: i32) -> Self {
        Self((v.max(0) as u32) << 4)
    }
    fn floor(self) -> u32 {
        self.0 >> 4
    }
    fn ceil(self) -> u32 {
        (self.0 + Self::ONE.0 - 1) >> 4
    }
    fn sat_sub(self, o: Self) -> Self {
        Self(self.0.saturating_sub(o.0))
    }
    fn sqrt(self) -> Self {
        Self(self.0.isqrt())
    }
}

impl core::ops::Add for S {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0)
    }
}

impl core::ops::Sub for S {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self(self.0 - o.0)
    }
}

impl core::ops::Mul for S {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self(self.0 * o.0)
    }
}

/// One line of a rounded rectangle: Slint's `draw_rounded_rectangle_line`.
/// `span` is the visible (clipped) rectangle, `buf` the pixels of `line`
/// from `span.x + extra_left_clip` to `span.right() - extra_right_clip`.
#[allow(clippy::too_many_lines)] // kept as Slint has it, to compare
fn rounded_rectangle_line(
    span: &Rect,
    line: i32,
    rr: &RoundedRect,
    buf: &mut [u16],
    extra_left_clip: i32,
    extra_right_clip: i32,
) {
    let width = buf.len();
    let w = width as u32;
    let y1 = (line - span.y) + rr.top_clip;
    let y2 = (span.y + span.h - line) + rr.bottom_clip - 1;
    let y = y1.min(y2);
    let border = S::new(rr.width);
    let anti_alias = |x1: S, x2: S, f: &mut dyn FnMut(usize, u32)| {
        for x in x1.floor()..x2.ceil() {
            let cov = ((S::ONE + S::new(x as i32) - x1).0 << 8) / (S::ONE + x2 - x1).0;
            f(x as usize, cov);
        }
    };
    let rev = |x: S| (S::new(width as i32) + S::new(rr.right_clip + extra_right_clip)).sat_sub(x);
    let xxxx = |r: i32, y: i32| {
        let r = S::new(r);
        // How far the line is from the circle's centre.
        let y = r - S::new(y);
        // x = √(r² − y²), from the left edge: r − x.
        let x2 = r - (r * r).sat_sub(y * y).sqrt();
        let x1 = r - (r * r).sat_sub((y - S::ONE) * (y - S::ONE)).sqrt();
        let r2 = r.sat_sub(border);
        let x4 = r - (r2 * r2).sat_sub(y * y).sqrt();
        let x3 = r - (r2 * r2).sat_sub((y - S::ONE) * (y - S::ONE)).sqrt();
        (x1, x2, x3, x4)
    };
    let [tl, tr, br, bl] = rr.radii;
    let (x1, x2, x3, x4, x5, x6, x7, x8) = if tl == tr && tr == br && br == bl {
        let (x1, x2, x3, x4) = if y < tl {
            xxxx(tl, y)
        } else {
            (S::ZERO, S::ZERO, border, border)
        };
        (x1, x2, x3, x4, rev(x4), rev(x3), rev(x2), rev(x1))
    } else {
        let (x1, x2, x3, x4) = if y1 < tl {
            xxxx(tl, y)
        } else if y2 < bl {
            xxxx(bl, y)
        } else {
            (S::ZERO, S::ZERO, border, border)
        };
        let (x5, x6, x7, x8) = if y1 < tr {
            let x = xxxx(tr, y);
            (x.3, x.2, x.1, x.0)
        } else if y2 < br {
            let x = xxxx(br, y);
            (x.3, x.2, x.1, x.0)
        } else {
            (border, border, S::ZERO, S::ZERO)
        };
        (x1, x2, x3, x4, rev(x5), rev(x6), rev(x7), rev(x8))
    };
    let lc = rr.left_clip + extra_left_clip;
    let lcs = S::new(lc);
    let lcu = lc.max(0) as u32;
    let edge = if border == S::ZERO {
        rr.inner
    } else {
        rr.border
    };
    anti_alias(x1.sat_sub(lcs), x2.sat_sub(lcs), &mut |x, cov| {
        if x < width {
            blend(&mut buf[x], edge.scaled(cov));
        }
    });
    if y < rr.width {
        // The top or bottom border (x2 .. x7).
        let l = x2.ceil().saturating_sub(lcu).min(w) as usize;
        let r = x7.floor().min(w) as usize;
        if l < r {
            blend_slice(&mut buf[l..r], rr.border);
        }
    } else {
        if border > S::ZERO {
            // The left border (x2 .. x3), then its edge into the inside.
            if S::ONE + x2 <= x3 {
                let l = x2.ceil().saturating_sub(lcu).min(w) as usize;
                let r = x3.floor().saturating_sub(lcu).min(w) as usize;
                if l < r {
                    blend_slice(&mut buf[l..r], rr.border);
                }
            }
            anti_alias(x3.sat_sub(lcs), x4.sat_sub(lcs), &mut |x, cov| {
                if x < width {
                    blend(&mut buf[x], interpolate_color(cov, rr.border, rr.inner));
                }
            });
        }
        if rr.inner.a > 0 {
            // The inside (x4 .. x5).
            let begin = x4.ceil().saturating_sub(lcu).min(w);
            let end = x5.floor().min(w);
            if begin < end {
                blend_slice(&mut buf[begin as usize..end as usize], rr.inner);
            }
        }
        if border > S::ZERO {
            // The inside's edge into the right border (x5 .. x6), the border.
            anti_alias(x5, x6, &mut |x, cov| {
                if x < width {
                    blend(&mut buf[x], interpolate_color(cov, rr.inner, rr.border));
                }
            });
            if S::ONE + x6 <= x7 {
                let l = x6.ceil().min(w) as usize;
                let r = x7.floor().min(w) as usize;
                if l < r {
                    blend_slice(&mut buf[l..r], rr.border);
                }
            }
        }
    }
    anti_alias(x7, x8, &mut |x, cov| {
        if x < width {
            blend(&mut buf[x], edge.scaled(255 - cov));
        }
    });
}

/// A rectangle's inner and border colours as Slint draws them: a border
/// that is not opaque gets the colour of itself over the fill (Slint's
/// `draw_rectangle`), and no border at all if invisible.
fn rect_colors(fill: Color, border: i32, border_color: Color) -> (Pm, Pm, i32) {
    let inner = Pm::of(fill);
    let b = Pm::of(border_color);
    if b.a == 0 || border <= 0 {
        return (inner, b, 0);
    }
    if b.a == 255 {
        return (inner, b, border);
    }
    let ba = u16::from(b.a);
    let over = Pm {
        r: ((u16::from(inner.r) * (255 - ba)) / 255) as u8 + b.r,
        g: ((u16::from(inner.g) * (255 - ba)) / 255) as u8 + b.g,
        b: ((u16::from(inner.b) * (255 - ba)) / 255) as u8 + b.b,
        a: (u16::from(inner.a) + ba - (u16::from(inner.a) * ba) / 255) as u8,
    };
    (inner, over, border)
}

/// Blends `c` over the part of `r` on line `y` within `lo..hi`.
fn rect_span(px: &mut [u16], x0: i32, y: i32, lo: i32, hi: i32, r: &Rect, c: Pm) {
    if y < r.y || y >= r.bottom() {
        return;
    }
    let (a, b) = (lo.max(r.x), hi.min(r.right()));
    if a < b {
        blend_slice(&mut px[(a - x0) as usize..(b - x0) as usize], c);
    }
}

/// Draws the part of `op` on line `y` within `lo..hi` into `px` (which
/// holds pixels `x0..`).
fn draw_op(list: &DisplayList, op: &Op, y: i32, lo: i32, hi: i32, x0: i32, px: &mut [u16]) {
    let s = &op.shape;
    match op.kind {
        Kind::Rect {
            radii,
            border,
            border_color,
        } => {
            let (inner, bcol, border) = rect_colors(op.color, border, border_color);
            if radii != [0; 4] {
                let b = &op.bounds;
                let rr = RoundedRect {
                    radii,
                    width: border,
                    border: bcol,
                    inner,
                    left_clip: b.x - s.x,
                    right_clip: s.right() - b.right(),
                    top_clip: b.y - s.y,
                    bottom_clip: s.bottom() - b.bottom(),
                };
                let buf = &mut px[(lo - x0) as usize..(hi - x0) as usize];
                rounded_rectangle_line(b, y, &rr, buf, lo - b.x, b.right() - hi);
                return;
            }
            // Square: the inside less the border, then the border's four
            // sides (Slint's `draw_rectangle`).
            let clip = op.bounds;
            if inner.a > 0 {
                let r = Rect::new(
                    s.x + border,
                    s.y + border,
                    s.w - 2 * border,
                    s.h - 2 * border,
                )
                .intersect(&clip);
                rect_span(px, x0, y, lo, hi, &r, inner);
            }
            if border > 0 && bcol.a > 0 {
                let b = border;
                for r in [
                    Rect::new(s.x, s.y, s.w, b),
                    Rect::new(s.x, s.bottom() - b, s.w, b),
                    Rect::new(s.x, s.y + b, b, s.h - 2 * b),
                    Rect::new(s.right() - b, s.y + b, b, s.h - 2 * b),
                ] {
                    rect_span(px, x0, y, lo, hi, &r.intersect(&clip), bcol);
                }
            }
        }
        Kind::Glyphs { font, first, count } => {
            let font = FONTS[usize::from(font)];
            for g in list.glyphs_of(first, count) {
                let info = &font.glyphs[usize::from(g.index)];
                let (w, h) = (info.width as i32, info.height as i32);
                if y < g.y || y >= g.y + h {
                    continue;
                }
                let (a, b) = (lo.max(g.x), hi.min(g.x + w));
                if a >= b {
                    continue;
                }
                let row = &font.map(info)[((y - g.y) * w) as usize..][..w as usize];
                coverage_row(
                    &mut px[(a - x0) as usize..(b - x0) as usize],
                    &row[(a - g.x) as usize..(b - g.x) as usize],
                    op.color,
                );
            }
        }
        Kind::Custom { id } => {
            if let Some(g) = crate::gradient::get(id) {
                gradient_span(px, x0, y, lo, hi, s, &op.bounds, &g);
                return;
            }
            if let Some(pic) = crate::picture::get(id) {
                picture_span(px, x0, y, lo, hi, s, &pic, op.color.a);
                return;
            }
            // An icon: its coverage tinted, as a glyph (the shape is its
            // box, the map's size).
            let Some((map, side)) = crate::icon::coverage(id) else {
                return;
            };
            let row_i = y - s.y;
            if row_i < 0 || row_i as usize >= side {
                return;
            }
            let (a, b) = (lo.max(s.x), hi.min(s.x + side as i32));
            if a >= b {
                return;
            }
            let row = &map[row_i as usize * side..][..side];
            coverage_row(
                &mut px[(a - x0) as usize..(b - x0) as usize],
                &row[(a - s.x) as usize..(b - s.x) as usize],
                icon_color(op.color),
            );
        }
    }
}

/// The part of picture `pic` (at `s`'s top left, 1:1) on line `y` within
/// `lo..hi`, at opacity `alpha`.
#[allow(clippy::too_many_arguments)] // the line's coordinates, as rect_span's
fn picture_span(
    px: &mut [u16],
    x0: i32,
    y: i32,
    lo: i32,
    hi: i32,
    s: &Rect,
    pic: &Picture,
    alpha: u8,
) {
    let (w, h) = (i32::from(pic.width), i32::from(pic.height));
    let row_i = y - s.y;
    if row_i < 0 || row_i >= h {
        return;
    }
    let (a, b) = (lo.max(s.x), hi.min(s.x + w));
    if a >= b {
        return;
    }
    let dst = &mut px[(a - x0) as usize..(b - x0) as usize];
    let from = (row_i * w + a - s.x) as usize;
    let to = from + dst.len();
    match &pic.pixels {
        Pixels::Rgb565(src) if alpha == 255 => dst.copy_from_slice(&src[from..to]),
        Pixels::Rgb565(src) => {
            for (p, &c) in dst.iter_mut().zip(&src[from..to]) {
                let (r, g, b) = ((c >> 11) as u8, (c >> 5 & 0x3F) as u8, (c & 0x1F) as u8);
                let color = Color::rgba(r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2, alpha);
                blend(p, Pm::of(color));
            }
        }
        Pixels::Rgba8Premultiplied(src) => {
            for (p, &[r, g, b, a]) in dst.iter_mut().zip(&src[from..to]) {
                let c = Pm { r, g, b, a }.scaled(u32::from(alpha));
                if c.a == 255 {
                    *p = from_rgb(c.r, c.g, c.b);
                } else if c.a > 0 {
                    blend(p, c);
                }
            }
        }
    }
}

/// An icon's colour as Slint draws a path: premultiplied, then the alpha
/// taken out again for the mask (`process_path_mask`), so a translucent
/// colour loses a little of each channel (240 at 184/255 is 239).
fn icon_color(c: Color) -> Color {
    if c.a == u8::MAX || c.a == 0 {
        return c;
    }
    let pm = Pm::of(c);
    let unmul = |v: u8| (u16::from(v) * 255 / u16::from(pm.a)) as u8;
    Color::rgba(unmul(pm.r), unmul(pm.g), unmul(pm.b), pm.a)
}

/// Slint's `Rgb565Pixel::from_rgb_dithered` (a Wakey patch): ordered 4 × 4
/// Bayer dithering, the bits RGB565 drops becoming a pattern of the
/// neighbouring levels.
fn dithered(c: Pm, x: i32, y: i32) -> u16 {
    const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let t = BAYER[(y & 3) as usize][(x & 3) as usize];
    from_rgb(
        c.r.saturating_add(t / 2),
        c.g.saturating_add(t / 4),
        c.b.saturating_add(t / 2),
    )
}

/// Line `y` of the vertical gradient `g` filling `s`, within `lo..hi` of
/// `clip`: Slint's `draw_linear_gradient` for 180° (`start` 0), one command
/// per pair of stops, its clips as `process_rectangle_impl` works them out.
/// Each line takes the colour of where it lies between its two stops;
/// opaque, it is dithered (as Slint's full repaints place the pattern), else
/// blended.
#[allow(clippy::too_many_arguments)] // the line's coordinates, as rect_span's
fn gradient_span(
    px: &mut [u16],
    x0: i32,
    y: i32,
    lo: i32,
    hi: i32,
    s: &Rect,
    clip: &Rect,
    g: &crate::gradient::Gradient,
) {
    let (w, h) = (s.w as f32, s.h as f32);
    let pairs = g.stops.len().saturating_sub(1);
    for (i, pair) in g.stops.windows(2).enumerate() {
        let ((p1, c1), (p2, c2)) = (pair[0], pair[1]);
        let top_clip = clip.y - s.y - (h * p1).floor() as i32;
        let bottom_clip = s.bottom() - clip.bottom() - (h * (1.0 - p2)).ceil() as i32;
        let left_clip = clip.x - s.x - (w * (1.0 - p2)).ceil() as i32;
        let right_clip = s.right() - clip.right() - (w * p1).floor() as i32;
        let size_y = clip.h + top_clip + bottom_clip;
        let size_x = clip.w + left_clip + right_clip;
        if size_x == 0 || size_y == 0 {
            continue;
        }
        let p = 255 * (y - clip.y + top_clip) / size_y;
        // The first pair also fills above it, the last below it.
        if (i == 0 || p >= 0) && (i + 1 == pairs || p < 255) {
            let c = interpolate_color(p.clamp(0, 255) as u32, Pm::of(c1), Pm::of(c2));
            let span = &mut px[(lo - x0) as usize..(hi - x0) as usize];
            if c.a == u8::MAX {
                // The pattern repeats every 4 pixels: worked out once, then
                // copied (as Slint's patch does).
                let pattern: [u16; 4] = core::array::from_fn(|i| dithered(c, lo + i as i32, y));
                for chunk in span.chunks_mut(4) {
                    chunk.copy_from_slice(&pattern[..chunk.len()]);
                }
            } else {
                blend_slice(span, c);
            }
        }
    }
}

/// True if `op` covers all of `x0..x1` on line `y` with opaque pixels, so
/// nothing under it shows (Slint's patched `Scene::is_opaque_on_line`:
/// rectangles, rounded ones outside their corner lines; and an opaque
/// gradient, which draws every pixel of its lines).
fn covers(op: &Op, y: i32, x0: i32, x1: i32) -> bool {
    if let Kind::Custom { id } = op.kind {
        let b = &op.bounds;
        return b.x <= x0
            && b.right() >= x1
            && y >= b.y
            && y < b.bottom()
            && crate::gradient::get(id).is_some_and(|g| g.opaque());
    }
    let Kind::Rect {
        radii,
        border,
        border_color,
    } = op.kind
    else {
        return false;
    };
    let b = &op.bounds;
    if op.color.a != 255 || (border > 0 && border_color.a != 255) {
        return false;
    }
    if b.x > x0 || b.right() < x1 || y < b.y || y >= b.bottom() {
        return false;
    }
    let s = &op.shape;
    let top = radii[0].max(radii[1]);
    let bottom = radii[2].max(radii[3]);
    y >= s.y + top && y < s.bottom() - bottom
}

/// Draws everything `list` has on line `y` over `px`, the pixels from `x0`
/// on (`px` keeps what is not drawn over). Starts at the topmost operation
/// that covers the whole span opaquely: what lies under it never shows.
pub fn render_span(list: &DisplayList, y: i32, x0: i32, px: &mut [u16]) {
    let x1 = x0 + px.len() as i32;
    let touches = |op: &Op| {
        let b = &op.bounds;
        y >= b.y && y < b.bottom() && b.right() > x0 && b.x < x1
    };
    let first = list
        .ops
        .iter()
        .rposition(|op| touches(op) && covers(op, y, x0, x1))
        .unwrap_or(0);
    for op in &list.ops[first..] {
        if !touches(op) {
            continue;
        }
        let b = &op.bounds;
        draw_op(list, op, y, x0.max(b.x), x1.min(b.right()), x0, px);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_ends() {
        let mut p = 0x1234;
        blend(&mut p, Pm::default());
        assert_eq!(p, 0x1234);
        let mut p = 0x0000;
        blend_slice(core::slice::from_mut(&mut p), Pm::of(Color::WHITE));
        assert_eq!(p, 0xFFFF);
    }

    /// The colour of Slint's `rgb565_be_blend` test (premultiplied red at
    /// half strength over blue), its `Rgb565Pixel::blend` worked out by
    /// hand: red 127 · 2⁵⁄₂₅₅ → 15, blue 31 · 16⁄32 → 15.
    #[test]
    fn blend_as_slint() {
        let mut p = from_rgb(0, 0, 255);
        blend(
            &mut p,
            Pm {
                r: 127,
                g: 0,
                b: 0,
                a: 127,
            },
        );
        assert_eq!(p, 0x780F);
    }
}
