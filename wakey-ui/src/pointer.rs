//! A view that follows one finger from the moment it touches the view:
//! where it goes down, moves (even outside the view) and lifts, in the
//! view's own coordinates, as Slint's `TouchArea` with `pointer-event` and
//! `moved` gave them. The slider, the wheel and the segment are built on
//! it; buoyant's `Button` only knows taps.

use buoyant::environment::LayoutEnvironment;
use buoyant::event::{Event, EventContext, EventResult, TouchResult};
use buoyant::layout::ResolvedLayout;
use buoyant::primitives::{Point, ProposedDimensions};
use buoyant::render::IntrinsicShape;
use buoyant::transition::Opacity;
use buoyant::view::{ViewLayout, ViewMarker};
use core::marker::PhantomData;
use core::time::Duration;
use embedded_touch::{Phase, Touch};

/// What the finger did, in the view's coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Down(Point),
    Move(Point),
    Up(Point),
    /// The touch was taken away (another layer took it over): undo what
    /// it started.
    Cancel,
}

/// The view: built by `view(held)`, reporting its finger to `on`.
#[derive(Debug, Clone)]
pub struct Pointer<ViewFn, Inner, F> {
    view: ViewFn,
    on: F,
    _inner: PhantomData<Inner>,
}

impl<ViewFn, Inner: ViewMarker, F> Pointer<ViewFn, Inner, F> {
    pub fn new(on: F, view: ViewFn) -> Self
    where
        ViewFn: Fn(bool) -> Inner,
    {
        Self {
            view,
            on,
            _inner: PhantomData,
        }
    }
}

impl<ViewFn, Inner: ViewMarker, F> ViewMarker for Pointer<ViewFn, Inner, F>
where
    Inner::Renderables: IntrinsicShape,
{
    type Renderables = Inner::Renderables;
    type Transition = Opacity;
}

impl<Captures, Inner, ViewFn, F> ViewLayout<Captures> for Pointer<ViewFn, Inner, F>
where
    Captures: ?Sized,
    F: Fn(&mut Captures, Gesture, Duration),
    Inner: ViewLayout<Captures>,
    Inner::Renderables: IntrinsicShape,
    ViewFn: Fn(bool) -> Inner,
{
    /// The touch followed (its id), and the inner view's state.
    type State = (Option<u8>, Inner::State);
    type Sublayout = ResolvedLayout<Inner::Sublayout>;
    type FocusTree = Inner::FocusTree;

    fn transition(&self) -> Self::Transition {
        Opacity
    }

    fn build_state(&self, captures: &mut Captures) -> Self::State {
        (None, (self.view)(false).build_state(captures))
    }

    fn layout(
        &self,
        offer: &ProposedDimensions,
        env: &impl LayoutEnvironment,
        captures: &mut Captures,
        state: &mut Self::State,
    ) -> ResolvedLayout<Self::Sublayout> {
        let inner = (self.view)(state.0.is_some()).layout(offer, env, captures, &mut state.1);
        ResolvedLayout {
            resolved_size: inner.resolved_size,
            sublayouts: inner,
        }
    }

    fn render_tree(
        &self,
        layout: &Self::Sublayout,
        origin: Point,
        env: &impl LayoutEnvironment,
        captures: &mut Captures,
        state: &mut Self::State,
    ) -> Self::Renderables {
        (self.view)(state.0.is_some()).render_tree(
            &layout.sublayouts,
            origin,
            env,
            captures,
            &mut state.1,
        )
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
        touch: &Touch,
        context: &EventContext,
        render_tree: &mut Self::Renderables,
        captures: &mut Captures,
        state: &mut Self::State,
    ) -> TouchResult<Self::FocusTree> {
        let shape = render_tree.content_shape();
        let origin = shape.bounding_box().map_or(Point::zero(), |b| b.origin);
        let point: Point = touch.location.into();
        let local = Point::new(point.x - origin.x, point.y - origin.y);
        let ours = state.0 == Some(touch.id);
        let gesture = match touch.phase {
            Phase::Started if state.0.is_none() && shape.contains(point) => {
                state.0 = Some(touch.id);
                Gesture::Down(local)
            }
            Phase::Moved if ours => Gesture::Move(local),
            Phase::Ended if ours => {
                state.0 = None;
                Gesture::Up(local)
            }
            Phase::Cancelled if ours => {
                state.0 = None;
                Gesture::Cancel
            }
            _ => return TouchResult::Deferred,
        };
        (self.on)(captures, gesture, context.app_time);
        context.request_view_rebuild();
        TouchResult::Handled
    }
}
