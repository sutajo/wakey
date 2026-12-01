//! One line of text in a box, placed as Slint's `Text` places it: centred
//! is `box / 2 − text / 2`, each half in whole pixels (`i-slint-core`
//! `textlayout`), which differs by a pixel from buoyant's centring where
//! one of them is odd. The controls' labels are these.

use crate::color::Color;
use crate::font::PrerenderedFont;
use buoyant::environment::LayoutEnvironment;
use buoyant::event::{Event, EventContext, EventResult, TouchResult};
use buoyant::font::FontMetrics as _;
use buoyant::layout::ResolvedLayout;
use buoyant::primitives::geometry::Rectangle;
use buoyant::primitives::{Dimensions, Interpolate, Point, ProposedDimensions, Size};
use buoyant::render::{AnimatedJoin, AnimationDomain, ContentShape, IntrinsicShape, Render};
use buoyant::render_target::RenderTarget;
use buoyant::transition::Opacity;
use buoyant::view::{HorizontalTextAlignment, ViewLayout, ViewMarker, WrapStrategy};
use embedded_touch::Touch;

/// Where the line sits in its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

impl Align {
    /// Slint's: start 0, centre `space / 2 − content / 2`, end `space − content`.
    fn offset(self, space: i32, content: i32) -> i32 {
        match self {
            Self::Start => 0,
            Self::Center => space / 2 - content / 2,
            Self::End => space - content,
        }
    }
}

/// The view.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    text: String,
    font: &'static PrerenderedFont,
    color: Color,
    width: Option<u32>,
    height: Option<u32>,
    h: Align,
    v: Align,
}

/// `text` in `font` and `color`: as wide as the text and one line high,
/// unless [`Label::size`] gives it a box.
pub fn label(text: String, font: &'static PrerenderedFont, color: Color) -> Label {
    Label {
        text,
        font,
        color,
        width: None,
        height: None,
        h: Align::Start,
        v: Align::Start,
    }
}

impl Label {
    /// A box of `width` × `height` (`None`: the text's).
    #[must_use]
    pub fn size(mut self, width: Option<u32>, height: Option<u32>) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// Where the line sits in the box.
    #[must_use]
    pub fn align(mut self, h: Align, v: Align) -> Self {
        self.h = h;
        self.v = v;
        self
    }

    /// Centred both ways in `width` × `height`.
    #[must_use]
    pub fn centered_in(self, width: u32, height: u32) -> Self {
        self.size(Some(width), Some(height))
            .align(Align::Center, Align::Center)
    }

    fn line_height(&self) -> u32 {
        self.font.vertical_metrics().line_height()
    }
}

/// The render node: the box, and where the line is in it.
#[derive(Clone, Debug, PartialEq)]
pub struct LabelNode {
    origin: Point,
    size: Size,
    text: String,
    font: &'static PrerenderedFont,
    color: Color,
    /// The line's top left in the box.
    at: Point,
    line: Size,
}

impl ViewMarker for Label {
    type Renderables = LabelNode;
    type Transition = Opacity;
}

impl<Captures: ?Sized> ViewLayout<Captures> for Label {
    type State = ();
    type Sublayout = Dimensions;
    type FocusTree = ();

    fn transition(&self) -> Self::Transition {
        Opacity
    }

    fn build_state(&self, _captures: &mut Captures) -> Self::State {}

    fn layout(
        &self,
        _offer: &ProposedDimensions,
        _env: &impl LayoutEnvironment,
        _captures: &mut Captures,
        _state: &mut Self::State,
    ) -> ResolvedLayout<Self::Sublayout> {
        let w = self.width.unwrap_or_else(|| self.font.width(&self.text));
        let h = self.height.unwrap_or_else(|| self.line_height());
        let size: Dimensions = Size::new(w, h).into();
        ResolvedLayout {
            sublayouts: size,
            resolved_size: size,
        }
    }

    fn render_tree(
        &self,
        layout: &Self::Sublayout,
        origin: Point,
        _env: &impl LayoutEnvironment,
        _captures: &mut Captures,
        _state: &mut Self::State,
    ) -> Self::Renderables {
        let size: Size = (*layout).into();
        let line = Size::new(self.font.width(&self.text), self.line_height());
        let at = Point::new(
            self.h.offset(size.width as i32, line.width as i32),
            self.v.offset(size.height as i32, line.height as i32),
        );
        LabelNode {
            origin,
            size,
            text: self.text.clone(),
            font: self.font,
            color: self.color,
            at,
            line,
        }
    }

    fn handle_event(
        &self,
        _event: &Event,
        _context: &EventContext,
        _render_tree: &mut Self::Renderables,
        _captures: &mut Captures,
        _state: &mut Self::State,
        _focus: &mut Self::FocusTree,
    ) -> EventResult {
        EventResult::Deferred
    }

    fn handle_touch(
        &self,
        _touch: &Touch,
        _context: &EventContext,
        _render_tree: &mut Self::Renderables,
        _captures: &mut Captures,
        _state: &mut Self::State,
    ) -> TouchResult<Self::FocusTree> {
        TouchResult::Deferred
    }
}

impl AnimatedJoin for LabelNode {
    fn join_from(&mut self, source: &Self, domain: &AnimationDomain) {
        self.origin = Point::interpolate(source.origin, self.origin, domain.factor);
        self.color = Color::interpolate(source.color, self.color, domain.factor);
    }
}

impl IntrinsicShape for LabelNode {
    fn content_shape(&self) -> ContentShape {
        Rectangle::new(self.origin, self.size).into()
    }
}

impl Render<Color> for LabelNode {
    fn render(&self, target: &mut impl RenderTarget<ColorFormat = Color>, _style: &Color) {
        let text = buoyant::render::Text {
            origin: Point::new(self.origin.x + self.at.x, self.origin.y + self.at.y),
            size: (self.line.width as u16, self.line.height as u16),
            font: self.font,
            text: self.text.as_str(),
            attributes: (),
            alignment: HorizontalTextAlignment::Leading,
            max_lines: 1,
            wrap: WrapStrategy::Word,
        };
        // Clipped to the box, as Slint's `Text` (`overflow: clip`).
        let clip = Rectangle::new(self.origin, self.size);
        target.with_layer(|l| l.clip(&clip), |t| text.render(t, &self.color));
    }

    fn render_animated(
        target: &mut impl RenderTarget<ColorFormat = Color>,
        source: &Self,
        to: &Self,
        style: &Color,
        domain: &AnimationDomain,
    ) {
        let mut node = to.clone();
        node.join_from(source, domain);
        node.render(target, style);
    }
}
