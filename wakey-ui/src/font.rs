//! Pre-rendered fonts: glyph coverage maps built by `build.rs`.
//!
//! buoyant measures text with [`FontMetrics`]; the [`crate::Recorder`]
//! records which glyphs go where, and [`crate::raster`] blends their
//! coverage rows. [`FontRender::draw`] is therefore empty.

use buoyant::font::{Font, FontMetrics, FontRender, VMetrics};
use buoyant::primitives::geometry::Rectangle;
use buoyant::primitives::{Point, Size};
use buoyant::render_target::Surface;

/// One glyph: its advance, where its coverage map sits relative to the
/// pen position on the line's top edge, and where the map is stored.
#[derive(Debug)]
pub struct GlyphInfo {
    pub ch: char,
    pub advance: u32,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// Start of the map in [`PrerenderedFont::coverage`] (`width × height`
    /// bytes, row by row).
    pub offset: u32,
}

/// A font at one pixel size.
#[derive(Debug)]
pub struct PrerenderedFont {
    pub px: u16,
    pub ascent: i32,
    pub descent: i32,
    pub line_gap: i32,
    /// Sorted by character.
    pub glyphs: &'static [GlyphInfo],
    pub coverage: &'static [u8],
}

impl PrerenderedFont {
    /// Index of `ch`'s glyph in [`glyphs`](Self::glyphs).
    pub fn index(&self, ch: char) -> Option<usize> {
        self.glyphs.binary_search_by_key(&ch, |g| g.ch).ok()
    }

    pub fn glyph(&self, ch: char) -> Option<&GlyphInfo> {
        self.index(ch).map(|i| &self.glyphs[i])
    }

    /// The coverage map of glyph `g`.
    pub fn map(&self, g: &GlyphInfo) -> &'static [u8] {
        let start = g.offset as usize;
        &self.coverage[start..start + (g.width * g.height) as usize]
    }

    /// Width of `text` on one line, pixels.
    pub fn width(&self, text: &str) -> u32 {
        text.chars().map(|c| self.advance_of(c)).sum()
    }

    /// `ch`'s advance (0 if the font has no glyph for it).
    pub fn advance_of(&self, ch: char) -> u32 {
        self.glyph(ch).map_or(0, |g| g.advance)
    }
}

/// The same font: each is a `static`.
impl PartialEq for PrerenderedFont {
    fn eq(&self, other: &Self) -> bool {
        core::ptr::eq(self, other)
    }
}

impl FontMetrics for PrerenderedFont {
    fn rendered_size(&self, character: char) -> Option<Rectangle> {
        self.glyph(character)
            .map(|g| Rectangle::new(Point::new(g.left, g.top), Size::new(g.width, g.height)))
    }

    fn vertical_metrics(&self) -> VMetrics {
        VMetrics {
            ascent: self.ascent,
            descent: self.descent,
            line_spacing: self.line_gap,
        }
    }

    fn advance(&self, character: char) -> u32 {
        self.glyph(character).map_or(0, |g| g.advance)
    }
}

impl Font for PrerenderedFont {
    type Attributes = ();

    fn metrics(&self, _attributes: &()) -> impl FontMetrics {
        self
    }
}

impl<C> FontRender<C> for PrerenderedFont {
    /// Nothing: the recorder takes the glyphs from `draw_glyphs`.
    fn draw(
        &self,
        _character: char,
        _offset: Point,
        _color: C,
        _background_color: Option<C>,
        _attributes: &(),
        _surface: &mut impl Surface<Color = C>,
    ) {
    }
}

include!(concat!(env!("OUT_DIR"), "/fonts.rs"));

/// Every font, in the order the display list refers to them by.
pub static FONTS: [&PrerenderedFont; 5] = [&INTER_30, &INTER_40, &INTER_64, &INTER_72, &INTER_280];

/// The index in [`FONTS`] of the font at `font`'s address, if it is one.
pub fn font_index<F>(font: &F) -> Option<u8> {
    let addr = (font as *const F).cast::<()>();
    FONTS
        .iter()
        .position(|f| core::ptr::eq((*f as *const PrerenderedFont).cast::<()>(), addr))
        .map(|i| i as u8)
}
