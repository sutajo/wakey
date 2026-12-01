//! A view of fixed size that hands the target one operation by id
//! (`RenderTarget::draw_custom`, a vendored patch): what [`crate::raster`]
//! draws for it (an icon's coverage, a picture) never passes through
//! buoyant. The id's top bits say what it is, the rest which one.

use buoyant::environment::LayoutEnvironment;
use buoyant::event::{Event, EventContext, EventResult, TouchResult};
use buoyant::layout::ResolvedLayout;
use buoyant::primitives::geometry::Rectangle;
use buoyant::primitives::transform::LinearTransform;
use buoyant::primitives::{Dimensions, Interpolate, Point, ProposedDimensions, Size};
use buoyant::render::{AnimatedJoin, AnimationDomain, ContentShape, IntrinsicShape, Render};
use buoyant::render_target::{RenderTarget, SolidBrush};
use buoyant::transition::Opacity;
use buoyant::view::{ViewLayout, ViewMarker};
use embedded_touch::Touch;

/// Ids of icons ([`crate::icon`]).
pub const ICON: u32 = 0x1000_0000;
/// Ids of pictures ([`crate::picture`]).
pub const PICTURE: u32 = 0x2000_0000;
/// Ids of rectangles with four radii ([`corners`]): the radii are in the
/// id, 7 bits each (top left, top right, bottom right, bottom left).
pub const CORNERS: u32 = 0x3000_0000;
/// Ids of vertical gradients ([`crate::gradient`]).
pub const GRADIENT: u32 = 0x4000_0000;
/// The index part of an id.
pub const INDEX: u32 = 0x0FFF_FFFF;

/// The view: `width × height`, whatever it is offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Custom {
    id: u32,
    /// `None`: whatever it is offered, as a shape.
    size: Option<(u32, u32)>,
}

impl Custom {
    /// `width × height`, whatever it is offered.
    pub const fn new(id: u32, width: u32, height: u32) -> Self {
        Self {
            id,
            size: Some((width, height)),
        }
    }

    /// As large as it is offered (like buoyant's shapes).
    pub const fn flexible(id: u32) -> Self {
        Self { id, size: None }
    }
}

/// A rectangle filled with the foreground colour, as large as offered,
/// with its own radius per corner (Slint's `border-top-left-radius` …),
/// each up to 127 px; buoyant's shapes have one radius.
pub fn corners(top_left: u8, top_right: u8, bottom_right: u8, bottom_left: u8) -> Custom {
    let r = |v: u8| u32::from(v.min(127));
    Custom::flexible(
        CORNERS | r(top_left) << 21 | r(top_right) << 14 | r(bottom_right) << 7 | r(bottom_left),
    )
}

/// The radii a [`CORNERS`] id carries.
pub fn corner_radii(id: u32) -> Option<[i32; 4]> {
    (id & !INDEX == CORNERS).then(|| {
        let r = |shift: u32| ((id >> shift) & 0x7F) as i32;
        [r(21), r(14), r(7), r(0)]
    })
}

/// Its render node: the id where it was laid out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomNode {
    pub id: u32,
    pub origin: Point,
    pub size: Size,
}

impl ViewMarker for Custom {
    type Renderables = CustomNode;
    type Transition = Opacity;
}

impl<Captures: ?Sized> ViewLayout<Captures> for Custom {
    type State = ();
    type Sublayout = Dimensions;
    type FocusTree = ();

    fn transition(&self) -> Self::Transition {
        Opacity
    }

    fn build_state(&self, _captures: &mut Captures) -> Self::State {}

    fn layout(
        &self,
        offer: &ProposedDimensions,
        _env: &impl LayoutEnvironment,
        _captures: &mut Captures,
        _state: &mut Self::State,
    ) -> ResolvedLayout<Self::Sublayout> {
        let size: Dimensions = match self.size {
            Some((w, h)) => Size::new(w, h).into(),
            None => offer.resolve_most_flexible(Size::zero(), Size::new(1, 1)),
        };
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
        CustomNode {
            id: self.id,
            origin,
            size: (*layout).into(),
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

impl AnimatedJoin for CustomNode {
    fn join_from(&mut self, source: &Self, domain: &AnimationDomain) {
        self.origin = Point::interpolate(source.origin, self.origin, domain.factor);
    }
}

impl IntrinsicShape for CustomNode {
    fn content_shape(&self) -> ContentShape {
        Rectangle::new(self.origin, self.size).into()
    }
}

impl<C: Copy> Render<C> for CustomNode {
    fn render(&self, target: &mut impl RenderTarget<ColorFormat = C>, style: &C) {
        target.draw_custom(
            LinearTransform::default(),
            &SolidBrush::new(*style),
            &Rectangle::new(self.origin, self.size),
            self.id,
        );
    }

    fn render_animated(
        target: &mut impl RenderTarget<ColorFormat = C>,
        source: &Self,
        to: &Self,
        style: &C,
        domain: &AnimationDomain,
    ) {
        let mut node = to.clone();
        node.join_from(source, domain);
        node.render(target, style);
    }
}
