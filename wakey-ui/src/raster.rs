//! Drawing a recorded frame line by line into RGB565.
//!
//! [`render_span`] draws every operation that touches one span of one line,
//! back to front, over what the line holds already (the backdrop, or the
//! sky): what the firmware's PPA path asks for, one line at a time.

use crate::font::FONTS;
use crate::recorder::{DisplayList, Kind, Op, Rect};

/// Blends `src` over `dst` with alpha `a` (0–255), both RGB565: the
/// channels are spread over a 32-bit word with room to multiply in place.
#[inline]
fn blend(dst: u16, src: u16, a: u32) -> u16 {
    let a = (a + 4) >> 3; // 0–32
    let d = (u32::from(dst) | u32::from(dst) << 16) & 0x07E0_F81F;
    let s = (u32::from(src) | u32::from(src) << 16) & 0x07E0_F81F;
    let r = d.wrapping_add(s.wrapping_sub(d).wrapping_mul(a) >> 5) & 0x07E0_F81F;
    (r | r >> 16) as u16
}

/// Fills `px` with `c` at alpha `a`.
#[inline]
fn fill(px: &mut [u16], c: u16, a: u32) {
    if a >= 255 {
        px.fill(c);
    } else if a > 0 {
        for p in px {
            *p = blend(*p, c, a);
        }
    }
}

/// Coverage (0–1) of the pixel (`x`, `y`) by the rounded rectangle `r`
/// with corner radius `radius`, from the distance of the pixel's centre to
/// the corner's arc.
#[inline]
fn coverage(x: i32, y: i32, r: &Rect, radius: i32) -> f32 {
    if x < r.x || x >= r.right() || y < r.y || y >= r.bottom() {
        return 0.0;
    }
    if radius <= 0 {
        return 1.0;
    }
    let rad = radius as f32;
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let left = (r.x + radius) as f32;
    let right = (r.right() - radius) as f32;
    let top = (r.y + radius) as f32;
    let bottom = (r.bottom() - radius) as f32;
    let dx = if px < left {
        left - px
    } else if px > right {
        px - right
    } else {
        return 1.0;
    };
    let dy = if py < top {
        top - py
    } else if py > bottom {
        py - bottom
    } else {
        return 1.0;
    };
    (rad - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0)
}

/// Draws the part of `op` on line `y` within `lo..hi` into `px` (which
/// holds pixels `x0..`).
fn draw_op(list: &DisplayList, op: &Op, y: i32, lo: i32, hi: i32, x0: i32, px: &mut [u16]) {
    let c = op.color.rgb565();
    let alpha = u32::from(op.color.a);
    let s = &op.shape;
    match op.kind {
        Kind::Fill { radius } => {
            let in_middle = radius == 0 || (y >= s.y + radius && y < s.bottom() - radius);
            if in_middle {
                let (a, b) = (lo.max(s.x), hi.min(s.right()));
                if a < b {
                    fill(&mut px[(a - x0) as usize..(b - x0) as usize], c, alpha);
                }
                return;
            }
            // A corner row: full between the arcs, per pixel on them.
            let inner_l = s.x + radius;
            let inner_r = s.right() - radius;
            for x in lo.max(s.x)..hi.min(inner_l) {
                let cov = coverage(x, y, s, radius);
                if cov > 0.0 {
                    let p = &mut px[(x - x0) as usize];
                    *p = blend(*p, c, (cov * alpha as f32) as u32);
                }
            }
            let (a, b) = (lo.max(inner_l), hi.min(inner_r));
            if a < b {
                fill(&mut px[(a - x0) as usize..(b - x0) as usize], c, alpha);
            }
            for x in lo.max(inner_r)..hi.min(s.right()) {
                let cov = coverage(x, y, s, radius);
                if cov > 0.0 {
                    let p = &mut px[(x - x0) as usize];
                    *p = blend(*p, c, (cov * alpha as f32) as u32);
                }
            }
        }
        Kind::Stroke { radius, width } => {
            let inner = Rect::new(s.x + width, s.y + width, s.w - 2 * width, s.h - 2 * width);
            let r_in = (radius - width).max(0);
            let band = |x: i32| {
                let cov = coverage(x, y, s, radius) - coverage(x, y, &inner, r_in);
                (cov.max(0.0) * alpha as f32) as u32
            };
            let middle = !inner.is_empty() && y >= inner.y + r_in && y < inner.bottom() - r_in;
            let ranges = if middle {
                [(s.x, inner.x + r_in), (inner.right() - r_in, s.right())]
            } else {
                [(s.x, s.right()), (0, 0)]
            };
            for (a, b) in ranges {
                for x in lo.max(a)..hi.min(b) {
                    let a = band(x);
                    if a > 0 {
                        let p = &mut px[(x - x0) as usize];
                        *p = if a >= 255 { c } else { blend(*p, c, a) };
                    }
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
                let map = font.map(info);
                let row = &map[((y - g.y) * w) as usize..][..w as usize];
                let src = &row[(a - g.x) as usize..(b - g.x) as usize];
                let dst = &mut px[(a - x0) as usize..(b - x0) as usize];
                for (p, &cov) in dst.iter_mut().zip(src) {
                    if cov == 0 {
                        continue;
                    }
                    let a = u32::from(cov) * alpha / 255;
                    *p = if a >= 255 { c } else { blend(*p, c, a) };
                }
            }
        }
        Kind::Custom { id } => {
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
            let src = &row[(a - s.x) as usize..(b - s.x) as usize];
            let dst = &mut px[(a - x0) as usize..(b - x0) as usize];
            for (p, &cov) in dst.iter_mut().zip(src) {
                if cov == 0 {
                    continue;
                }
                let a = u32::from(cov) * alpha / 255;
                *p = if a >= 255 { c } else { blend(*p, c, a) };
            }
        }
    }
}

/// Draws everything `list` has on line `y` over `px`, the pixels from `x0`
/// on (`px` keeps what is not drawn over).
pub fn render_span(list: &DisplayList, y: i32, x0: i32, px: &mut [u16]) {
    let x1 = x0 + px.len() as i32;
    for op in &list.ops {
        let b = &op.bounds;
        if y < b.y || y >= b.bottom() || b.right() <= x0 || b.x >= x1 {
            continue;
        }
        let (lo, hi) = (x0.max(b.x), x1.min(b.right()));
        draw_op(list, op, y, lo, hi, x0, px);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_ends() {
        assert_eq!(blend(0x0000, 0xFFFF, 255), 0xFFFF);
        assert_eq!(blend(0x1234, 0xFFFF, 0), 0x1234);
    }
}
