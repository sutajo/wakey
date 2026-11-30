//! Recording a frame: buoyant's [`RenderTarget`] that writes down what to
//! draw instead of drawing it.
//!
//! Each operation keeps its geometry in screen pixels (the layer's
//! transform applied), the clip it is drawn under, its colour with the
//! layer's alpha folded in, and a hash of all that, by which [`crate::damage`]
//! tells unchanged operations from changed ones.

use crate::color::Color;
use crate::font::{self, FONTS};
use buoyant::font::FontRender;
use buoyant::primitives::geometry::{Rectangle, Shape};
use buoyant::primitives::transform::{CoordinateSpaceTransform as _, LinearTransform};
use buoyant::primitives::{Pixel, Point, Size};
use buoyant::render_target::{
    Brush, Glyph, LayerConfig, LayerHandle, RenderTarget, Stroke, Surface,
};

/// A rectangle in screen pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(&self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub const fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    /// The overlap, or an empty rectangle.
    #[must_use]
    pub fn intersect(&self, o: &Self) -> Self {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        if r <= x || b <= y {
            Self::default()
        } else {
            Self::new(x, y, r - x, b - y)
        }
    }

    /// The bounding box of both (an empty one counts as nothing).
    #[must_use]
    pub fn union(&self, o: &Self) -> Self {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        Self::new(
            x,
            y,
            self.right().max(o.right()) - x,
            self.bottom().max(o.bottom()) - y,
        )
    }

    pub const fn area(&self) -> i64 {
        if self.is_empty() {
            0
        } else {
            self.w as i64 * self.h as i64
        }
    }
}

impl From<&Rectangle> for Rect {
    fn from(r: &Rectangle) -> Self {
        Self::new(
            r.origin.x,
            r.origin.y,
            r.size.width as i32,
            r.size.height as i32,
        )
    }
}

/// What an operation draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A rectangle as Slint draws one: filled with the operation's colour,
    /// a border `border` pixels wide inside its edge in `border_color`, and
    /// corner radii (top left, top right, bottom right, bottom left; all 0:
    /// square; a circle is a square with half its side). buoyant's fill and
    /// the stroke of the same shape after it become one (`Recorder`).
    Rect {
        radii: [i32; 4],
        border: i32,
        border_color: Color,
    },
    /// `count` glyphs from `first` in [`DisplayList::glyphs`], of font
    /// `font` (index in [`FONTS`]).
    Glyphs { font: u8, first: u32, count: u32 },
    /// Something only the target knows ([`RenderTarget::draw_custom`]).
    Custom { id: u32 },
}

/// One recorded drawing operation.
#[derive(Clone, Debug)]
pub struct Op {
    pub kind: Kind,
    /// The geometry in screen pixels, before clipping.
    pub shape: Rect,
    /// What it may touch: the shape (or the glyphs' extent) within the clip.
    pub bounds: Rect,
    pub color: Color,
    /// Of everything above (and the glyphs): equal hashes, equal pixels.
    pub hash: u64,
}

/// A placed glyph: its coverage map's top left on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlacedGlyph {
    pub x: i32,
    pub y: i32,
    /// Index in the font's glyph table.
    pub index: u16,
}

/// A recorded frame, back to front.
#[derive(Debug, Default)]
pub struct DisplayList {
    pub ops: Vec<Op>,
    pub glyphs: Vec<PlacedGlyph>,
}

impl DisplayList {
    pub fn clear(&mut self) {
        self.ops.clear();
        self.glyphs.clear();
    }

    /// The placed glyphs of a [`Kind::Glyphs`] operation.
    pub fn glyphs_of(&self, first: u32, count: u32) -> &[PlacedGlyph] {
        &self.glyphs[first as usize..(first + count) as usize]
    }
}

/// FNV-1a, 64 bits: small and fast, for the operation hashes.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn word(&mut self, v: i64) {
        for b in v.to_le_bytes() {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn rect(&mut self, r: &Rect) {
        self.word(i64::from(r.x) << 32 | i64::from(r.y as u32));
        self.word(i64::from(r.w) << 32 | i64::from(r.h as u32));
    }
}

/// Records one frame into a [`DisplayList`].
#[derive(Debug)]
pub struct Recorder<'a> {
    list: &'a mut DisplayList,
    layer: LayerConfig<Color>,
    animating: bool,
}

impl<'a> Recorder<'a> {
    /// A recorder for a screen of `size` that appends to `list` (clear it
    /// first for a new frame).
    pub fn new(list: &'a mut DisplayList, size: Size) -> Self {
        Self {
            list,
            layer: LayerConfig::new_sized(size),
            animating: false,
        }
    }

    /// Whether an animation was still running in what was recorded.
    pub fn animating(&self) -> bool {
        self.animating
    }

    fn clip(&self) -> Rect {
        Rect::from(&self.layer.clip_rect)
    }

    /// The brush's colour with the layer's alpha folded in.
    fn color<C: Into<Color>>(&self, brush: &impl Brush<ColorFormat = C>) -> Option<Color> {
        let c: Color = brush.as_solid()?.into();
        let a = u16::from(c.a) * u16::from(self.layer.alpha) / 255;
        Some(c.with_alpha(a as u8))
    }

    /// The hash of `op` (its own field not counted).
    fn hash(&self, op: &Op) -> u64 {
        let color = |c: &Color| i64::from(u32::from_le_bytes([c.r, c.g, c.b, c.a]));
        let mut h = Fnv::new();
        match &op.kind {
            Kind::Rect {
                radii,
                border,
                border_color,
            } => {
                h.word(1);
                h.word(i64::from(radii[0]) << 32 | i64::from(radii[1] as u32));
                h.word(i64::from(radii[2]) << 32 | i64::from(radii[3] as u32));
                h.word(i64::from(*border));
                h.word(color(border_color));
            }
            Kind::Glyphs { font, first, count } => {
                h.word(3);
                h.word(i64::from(*font));
                for g in self.list.glyphs_of(*first, *count) {
                    h.word(i64::from(g.x) << 32 | i64::from(g.y as u32));
                    h.word(i64::from(g.index));
                }
            }
            Kind::Custom { id } => {
                h.word(4);
                h.word(i64::from(*id));
            }
        }
        h.rect(&op.shape);
        h.rect(&op.bounds);
        h.word(color(&op.color));
        h.0
    }

    fn push(&mut self, kind: Kind, shape: Rect, bounds: Rect, color: Color) {
        if bounds.is_empty() {
            return;
        }
        let border_visible = matches!(&kind, Kind::Rect { border, border_color, .. } if *border > 0 && border_color.a > 0);
        if color.a == 0 && !border_visible {
            return;
        }
        let mut op = Op {
            kind,
            shape,
            bounds,
            color,
            hash: 0,
        };
        op.hash = self.hash(&op);
        self.list.ops.push(op);
    }

    /// Records a stroke: merged into the fill of the same shape just before
    /// it, if there is one (Slint draws a rectangle's fill and border as one
    /// item, blending the border's inner edge into the fill); else a
    /// rectangle with only a border.
    fn push_stroke(
        &mut self,
        shape: Rect,
        bounds: Rect,
        radii: [i32; 4],
        width: i32,
        color: Color,
    ) {
        if let Some(last) = self.list.ops.last()
            && last.shape == shape
            && last.bounds == bounds
            && matches!(last.kind, Kind::Rect { radii: r, border: 0, .. } if r == radii)
        {
            let mut op = self.list.ops.pop().expect("last");
            op.kind = Kind::Rect {
                radii,
                border: width,
                border_color: color,
            };
            op.hash = self.hash(&op);
            self.list.ops.push(op);
            return;
        }
        let kind = Kind::Rect {
            radii,
            border: width,
            border_color: color,
        };
        self.push(kind, shape, bounds, Color::TRANSPARENT);
    }

    /// The shape in screen pixels as (rectangle, corner radius), or `None`
    /// for shapes drawn otherwise (paths: icons go through `draw_custom`).
    fn geometry(shape: &impl Shape, transform: &LinearTransform) -> Option<(Rect, i32)> {
        if let Some(r) = shape.as_rect() {
            return Some((Rect::from(&r.applying(transform)), 0));
        }
        if let Some(r) = shape.as_rounded_rect() {
            let r = r.applying(transform);
            let rect = Rect::new(
                r.origin.x,
                r.origin.y,
                r.size.width as i32,
                r.size.height as i32,
            );
            let radius = (r.radius as i32).min(rect.w / 2).min(rect.h / 2);
            return Some((rect, radius));
        }
        if let Some(c) = shape.as_circle() {
            let c = c.applying(transform);
            let d = c.diameter as i32;
            return Some((Rect::new(c.origin.x, c.origin.y, d, d), d / 2));
        }
        None
    }
}

/// `raw_surface` for views that draw pixel by pixel: drops them (Wakey's
/// views hand pictures over by `draw_custom`).
#[derive(Debug)]
pub struct NoSurface {
    bounds: Rectangle,
}

impl Surface for NoSurface {
    type Color = Color;

    fn bounding_box(&self) -> Rectangle {
        self.bounds.clone()
    }

    fn draw_iter<I>(&mut self, _pixels: I)
    where
        I: IntoIterator<Item = Pixel<Color>>,
    {
    }
}

impl RenderTarget for Recorder<'_> {
    type ColorFormat = Color;

    fn size(&self) -> Size {
        self.layer.clip_rect.size
    }

    fn clear(&mut self, color: Color) {
        let all = self.clip();
        let kind = Kind::Rect {
            radii: [0; 4],
            border: 0,
            border_color: Color::TRANSPARENT,
        };
        self.push(kind, all, all, color);
    }

    fn clip_rect(&self) -> Rectangle {
        self.layer.clip_rect.applying_inverse(&self.layer.transform)
    }

    fn with_layer<LayerFn, DrawFn>(&mut self, layer_fn: LayerFn, draw_fn: DrawFn)
    where
        LayerFn: FnOnce(LayerHandle<Color>) -> LayerHandle<Color>,
        DrawFn: FnOnce(&mut Self),
    {
        let saved = self.layer.clone();
        let mut layer = self.layer.clone();
        layer_fn(LayerHandle::new(&mut layer));
        self.layer = layer;
        draw_fn(self);
        self.layer = saved;
    }

    fn alpha(&self) -> u8 {
        self.layer.alpha
    }

    fn background_hint(&self) -> Option<Color> {
        // Alpha is blended for real (`raster`): no hint needed.
        None
    }

    fn report_active_animation(&mut self) {
        self.animating = true;
    }

    fn clear_animation_status(&mut self) -> bool {
        core::mem::take(&mut self.animating)
    }

    fn fill<C: Into<Color>>(
        &mut self,
        transform: impl Into<LinearTransform>,
        brush: &impl Brush<ColorFormat = C>,
        _brush_offset: Option<Point>,
        shape: &impl Shape,
    ) {
        let transform = transform.into().applying(&self.layer.transform);
        let (Some((rect, radius)), Some(color)) =
            (Self::geometry(shape, &transform), self.color(brush))
        else {
            return;
        };
        let bounds = rect.intersect(&self.clip());
        let kind = Kind::Rect {
            radii: [radius; 4],
            border: 0,
            border_color: Color::TRANSPARENT,
        };
        self.push(kind, rect, bounds, color);
    }

    fn stroke<C: Into<Color>>(
        &mut self,
        stroke: &Stroke,
        transform: impl Into<LinearTransform>,
        brush: &impl Brush<ColorFormat = C>,
        _brush_offset: Option<Point>,
        shape: &impl Shape,
    ) {
        let transform = transform.into().applying(&self.layer.transform);
        let (Some((rect, radius)), Some(color)) =
            (Self::geometry(shape, &transform), self.color(brush))
        else {
            return;
        };
        let width = (stroke.width as i32).max(1);
        // buoyant's `stroked` (inner) hands over the shape inset by half the
        // width, to stroke along its line; Slint draws a border inside the
        // whole shape, the same pixels: grow it back.
        let half = width / 2;
        let rect = Rect::new(
            rect.x - half,
            rect.y - half,
            rect.w + 2 * half,
            rect.h + 2 * half,
        );
        let radius = if radius > 0 { radius + half } else { 0 };
        let bounds = rect.intersect(&self.clip());
        self.push_stroke(rect, bounds, [radius; 4], width, color);
    }

    fn draw_glyphs<C: Into<Color>, F: FontRender<Color>>(
        &mut self,
        offset: Point,
        brush: &impl Brush<ColorFormat = C>,
        glyphs: impl Iterator<Item = Glyph>,
        font: &F,
        _font_attributes: &F::Attributes,
        _conservative_bounds: &Rectangle,
    ) {
        let (Some(index), Some(color)) = (font::font_index(font), self.color(brush)) else {
            return;
        };
        let font = FONTS[usize::from(index)];
        let origin = offset.applying(&self.layer.transform);
        let first = self.list.glyphs.len() as u32;
        let mut extent = Rect::default();
        for glyph in glyphs {
            let Some(i) = font.index(glyph.character) else {
                continue;
            };
            let g = &font.glyphs[i];
            if g.width == 0 || g.height == 0 {
                continue;
            }
            let placed = PlacedGlyph {
                x: origin.x + glyph.offset.x + g.left,
                y: origin.y + glyph.offset.y + g.top,
                index: i as u16,
            };
            extent = extent.union(&Rect::new(
                placed.x,
                placed.y,
                g.width as i32,
                g.height as i32,
            ));
            self.list.glyphs.push(placed);
        }
        let count = self.list.glyphs.len() as u32 - first;
        if count == 0 {
            return;
        }
        let bounds = extent.intersect(&self.clip());
        let kind = Kind::Glyphs {
            font: index,
            first,
            count,
        };
        self.push(kind, extent, bounds, color);
    }

    fn draw_custom<C: Into<Color>>(
        &mut self,
        transform: impl Into<LinearTransform>,
        brush: &impl Brush<ColorFormat = C>,
        bounds: &Rectangle,
        id: u32,
    ) {
        let transform = transform.into().applying(&self.layer.transform);
        let rect = Rect::from(&bounds.applying(&transform));
        let color = self.color(brush).unwrap_or(Color::WHITE);
        let clipped = rect.intersect(&self.clip());
        if let Some(radii) = crate::custom::corner_radii(id) {
            // As a rectangle: drawn as Slint draws one with these radii.
            let half = |v: i32| v.min(rect.w / 2).min(rect.h / 2);
            let kind = Kind::Rect {
                radii: radii.map(half),
                border: 0,
                border_color: Color::TRANSPARENT,
            };
            self.push(kind, rect, clipped, color);
            return;
        }
        self.push(Kind::Custom { id }, rect, clipped, color);
    }

    fn raw_surface(&mut self, origin: Point) -> impl Surface<Color = Color> + '_ {
        let clip = self.clip_rect();
        NoSurface {
            bounds: Rectangle::new(clip.origin - origin, clip.size),
        }
    }
}
