//! Frames around tiles of a list's rows ([`Layout::frames`]): the photo
//! grid's selection. They are not part of the rows' pictures: the layer
//! blends them into the frame buffer after its copies, so selecting a tile
//! costs two frames of copying (~15 ms each), not rendering its row again
//! (four thumbnails from the card and a Slint render).
//!
//! A frame lies inside the tile's edge (`thickness` px, rounded with the
//! tile's `radius`, anti-aliased with 4 × 4 samples), so two framed
//! neighbours keep the gap between them.

use super::Layout;
use crate::display::{HEIGHT, WIDTH, cache};
use crate::ui::dim;

/// The tiles' shape and the frame (landscape px).
#[derive(Clone, Copy, Debug)]
pub struct Frames {
    pub tile_w: usize,
    pub tile_h: usize,
    /// From one tile's left edge to the next one's.
    pub pitch_x: usize,
    pub thickness: usize,
    pub radius: usize,
    /// RGB565, undimmed.
    pub colour: u16,
}

/// A frame's pixels: per landscape column of the tile, runs of weights
/// (0..=16) down the column, from tile y `y0`.
pub(super) struct FrameMask {
    frames: Frames,
    runs: Vec<(usize, usize, Vec<u8>)>,
}

/// True if (`x`, `y`) lies inside the rectangle `x0..x1` × `y0..y1` with
/// corners rounded by `r`.
fn inside(x: f32, y: f32, (x0, y0, x1, y1): (f32, f32, f32, f32), r: f32) -> bool {
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    let cx = x.clamp(x0 + r, x1 - r);
    let cy = y.clamp(y0 + r, y1 - r);
    (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

impl FrameMask {
    pub(super) fn new(frames: Frames) -> Self {
        let Frames {
            tile_w: w,
            tile_h: h,
            thickness: t,
            radius: r,
            ..
        } = frames;
        let outer = (0.0, 0.0, w as f32, h as f32);
        let inner = (t as f32, t as f32, (w - t) as f32, (h - t) as f32);
        let (ro, ri) = (r as f32, r.saturating_sub(t) as f32);
        let weight = |x: usize, y: usize| -> u8 {
            let mut n = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    if inside(px, py, outer, ro) && !inside(px, py, inner, ri) {
                        n += 1;
                    }
                }
            }
            n
        };
        let mut runs = Vec::new();
        for x in 0..w {
            let mut run: Option<(usize, Vec<u8>)> = None;
            for y in 0..h {
                let a = weight(x, y);
                match (&mut run, a) {
                    (Some((_, v)), a) if a > 0 => v.push(a),
                    (None, a) if a > 0 => run = Some((y, vec![a])),
                    (Some(_), _) => {
                        let (y0, v) = run.take().expect("run");
                        runs.push((x, y0, v));
                    }
                    (None, _) => {}
                }
            }
            if let Some((y0, v)) = run {
                runs.push((x, y0, v));
            }
        }
        Self { frames, runs }
    }

    /// Blends the frame of the tile whose top left corner is at landscape
    /// (`tx`, `ty`) into `fb`, only within landscape lines `clip`.
    ///
    /// # Safety
    ///
    /// `fb` must be a whole frame buffer that holds the frame's copies and
    /// that no DMA engine writes meanwhile; the tile's columns must be on
    /// the screen.
    pub(super) unsafe fn apply(
        &self,
        fb: *mut u16,
        tx: usize,
        ty: isize,
        clip: core::ops::Range<isize>,
    ) {
        let colour = dim::scale(self.frames.colour);
        for (x, y0, weights) in &self.runs {
            let top = ty + *y0 as isize;
            let from = clip.start.max(top);
            let to = clip.end.min(top + weights.len() as isize);
            if from >= to {
                continue;
            }
            let n = (to - from) as usize;
            let skip = (from - top) as usize;
            // SAFETY: inside the frame buffer (the tile's column is on the
            // screen, lines within the list's area), which no DMA writes now
            // (the caller's contract). Each run is written back at once, so
            // the invalidated lines hold no other CPU writes.
            let run = unsafe {
                let px = fb.add((HEIGHT - 1 - (tx + x)) * WIDTH + from as usize);
                cache::invalidate(px, n);
                core::slice::from_raw_parts_mut(px, n)
            };
            for (p, &a) in run.iter_mut().zip(&weights[skip..]) {
                *p = super::corners::blend565(*p, colour, a);
            }
            // SAFETY: the same run.
            unsafe { cache::writeback(run.as_mut_ptr(), n) };
        }
    }

    pub(super) fn frames(&self) -> &Frames {
        &self.frames
    }
}

/// The frames of `layout`, if it has any.
pub(super) fn mask(layout: &Layout) -> Option<FrameMask> {
    layout.frames.map(FrameMask::new)
}
