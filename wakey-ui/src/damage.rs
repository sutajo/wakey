//! What changed between two frames, as a few rectangles to repaint.
//!
//! An operation whose hash is in both frames' lists drew the same pixels in
//! both; every other operation's area is damaged (where it is now, and where
//! it was). The areas are collected into a [`Region`] by the rules Wakey's
//! patched Slint used (`firmware/vendor/i-slint-core`, `DirtyRegion::add_box`):
//! at most [`Region::MAX`] rectangles, and no screen line in more than two of
//! them, as the PPA path keeps only three strips open.

use crate::recorder::{DisplayList, Rect};

/// A set of rectangles to repaint.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Region {
    rects: Vec<Rect>,
}

impl Region {
    /// The most rectangles kept; more are merged into the one that grows least.
    pub const MAX: usize = 16;

    pub fn full(r: Rect) -> Self {
        Self { rects: vec![r] }
    }

    pub fn rects(&self) -> &[Rect] {
        &self.rects
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn clear(&mut self) {
        self.rects.clear();
    }

    pub fn bounding_box(&self) -> Rect {
        self.rects.iter().fold(Rect::default(), |a, r| a.union(r))
    }

    /// Adds `b`. A rectangle sharing lines with two or more others is merged
    /// with them into their union (one wide band).
    pub fn add(&mut self, mut b: Rect) {
        if b.is_empty() {
            return;
        }
        let sharing_lines = |r: &Rect, b: &Rect| r.y < b.bottom() && b.y < r.bottom();
        loop {
            if self.rects.iter().filter(|r| sharing_lines(r, &b)).count() < 2 {
                break;
            }
            self.rects.retain(|r| {
                if sharing_lines(r, &b) {
                    b = b.union(r);
                    false
                } else {
                    true
                }
            });
        }
        let contains = |outer: &Rect, inner: &Rect| outer.intersect(inner) == *inner;
        if self.rects.iter().any(|r| contains(r, &b)) {
            return;
        }
        self.rects.retain(|r| !contains(&b, r));
        if self.rects.len() < Self::MAX {
            self.rects.push(b);
        } else {
            let best = (0..self.rects.len())
                .min_by_key(|&i| self.rects[i].union(&b).area() - self.rects[i].area())
                .expect("rectangles");
            self.rects[best] = self.rects[best].union(&b);
        }
    }

    /// Adds every rectangle of `other`.
    pub fn add_region(&mut self, other: &Self) {
        for r in &other.rects {
            self.add(*r);
        }
    }

    /// The disjoint pixel spans of line `y`, left to right.
    pub fn spans(&self, y: i32, out: &mut Vec<(i32, i32)>) {
        out.clear();
        out.extend(
            self.rects
                .iter()
                .filter(|r| r.y <= y && y < r.bottom())
                .map(|r| (r.x, r.right())),
        );
        out.sort_unstable();
        let mut merged = 0;
        for i in 0..out.len() {
            if merged > 0 && out[i].0 <= out[merged - 1].1 {
                out[merged - 1].1 = out[merged - 1].1.max(out[i].1);
            } else {
                out[merged] = out[i];
                merged += 1;
            }
        }
        out.truncate(merged);
    }
}

/// Adds to `region` the areas where `prev` and `next` differ.
pub fn diff(prev: &DisplayList, next: &DisplayList, region: &mut Region) {
    let mut a: Vec<(u64, Rect)> = prev.ops.iter().map(|o| (o.hash, o.bounds)).collect();
    let mut b: Vec<(u64, Rect)> = next.ops.iter().map(|o| (o.hash, o.bounds)).collect();
    let key = |e: &(u64, Rect)| e.0;
    a.sort_unstable_by_key(key);
    b.sort_unstable_by_key(key);
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        match (a.get(i), b.get(j)) {
            (Some(x), Some(y)) if x.0 == y.0 => {
                i += 1;
                j += 1;
            }
            (Some(x), Some(y)) if x.0 < y.0 => {
                region.add(x.1);
                i += 1;
            }
            (Some(_), Some(y)) => {
                region.add(y.1);
                j += 1;
            }
            (Some(x), None) => {
                region.add(x.1);
                i += 1;
            }
            (None, Some(y)) => {
                region.add(y.1);
                j += 1;
            }
            (None, None) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_of_keys_becomes_bands() {
        let mut r = Region::default();
        for i in 0..10 {
            r.add(Rect::new(i * 110, 400, 100, 88));
        }
        // No line in more than two rectangles, every key covered.
        assert!(r.rects().len() <= 2, "{:?}", r.rects());
        let mut spans = Vec::new();
        r.spans(440, &mut spans);
        for i in 0..10 {
            assert!(
                spans
                    .iter()
                    .any(|&(a, b)| a <= i * 110 && i * 110 + 100 <= b)
            );
        }
    }

    #[test]
    fn stacked_rows_stay_apart() {
        let mut r = Region::default();
        r.add(Rect::new(40, 132, 1200, 150));
        r.add(Rect::new(40, 294, 1200, 150));
        assert_eq!(r.rects().len(), 2);
    }

    #[test]
    fn two_side_by_side_stay_apart() {
        let mut r = Region::default();
        r.add(Rect::new(0, 0, 10, 10));
        r.add(Rect::new(100, 0, 10, 10));
        assert_eq!(r.rects().len(), 2);
    }

    #[test]
    fn spans_merge_overlaps() {
        let mut r = Region::default();
        r.add(Rect::new(0, 0, 50, 10));
        r.add(Rect::new(40, 5, 50, 10));
        let mut s = Vec::new();
        r.spans(7, &mut s);
        assert_eq!(s, vec![(0, 90)]);
    }
}
