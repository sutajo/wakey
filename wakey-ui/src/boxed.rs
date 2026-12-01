//! A view whose layout and render tree live on the heap. buoyant builds a
//! page's layout and render tree by value, level by level, on the render
//! loop's stack (64 KiB on the device, and no more internal RAM for a larger
//! one): a list of large rows (the alarm list's: ~1.5 KB of render tree
//! each) passed up through a dozen generic levels overflowed it. Boxed, a
//! row is built on the stack once and the levels above pass a pointer.

use buoyant::environment::LayoutEnvironment;
use buoyant::event::{Event, EventContext, EventResult, TouchResult};
use buoyant::layout::ResolvedLayout;
use buoyant::primitives::{Point, ProposedDimensions};
use buoyant::render::{AnimatedJoin, AnimationDomain, ContentShape, IntrinsicShape, Render};
use buoyant::render_target::RenderTarget;
use buoyant::view::{ViewLayout, ViewMarker};
use embedded_touch::Touch;

/// `view`, its layout and render tree boxed.
pub fn boxed<V>(view: V) -> Boxed<V> {
    Boxed(view)
}

/// The view ([`boxed`]).
#[derive(Debug, Clone)]
pub struct Boxed<V>(V);

/// Its render node: the inner one, on the heap.
#[derive(Debug, Clone, PartialEq)]
pub struct BoxedNode<T>(Box<T>);

impl<V: ViewMarker> ViewMarker for Boxed<V> {
    type Renderables = BoxedNode<V::Renderables>;
    type Transition = V::Transition;
}

impl<Captures, V> ViewLayout<Captures> for Boxed<V>
where
    Captures: ?Sized,
    V: ViewLayout<Captures>,
{
    type State = V::State;
    type Sublayout = Box<ResolvedLayout<V::Sublayout>>;
    type FocusTree = V::FocusTree;

    fn priority(&self) -> i8 {
        self.0.priority()
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn transition(&self) -> Self::Transition {
        self.0.transition()
    }

    fn build_state(&self, captures: &mut Captures) -> Self::State {
        self.0.build_state(captures)
    }

    fn layout(
        &self,
        offer: &ProposedDimensions,
        env: &impl LayoutEnvironment,
        captures: &mut Captures,
        state: &mut Self::State,
    ) -> ResolvedLayout<Self::Sublayout> {
        let inner = self.0.layout(offer, env, captures, state);
        ResolvedLayout {
            resolved_size: inner.resolved_size,
            sublayouts: Box::new(inner),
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
        BoxedNode(Box::new(self.0.render_tree(
            &layout.sublayouts,
            origin,
            env,
            captures,
            state,
        )))
    }

    fn handle_event(
        &self,
        event: &Event,
        context: &EventContext,
        render_tree: &mut Self::Renderables,
        captures: &mut Captures,
        state: &mut Self::State,
        focus: &mut Self::FocusTree,
    ) -> EventResult {
        self.0
            .handle_event(event, context, &mut render_tree.0, captures, state, focus)
    }

    fn handle_touch(
        &self,
        touch: &Touch,
        context: &EventContext,
        render_tree: &mut Self::Renderables,
        captures: &mut Captures,
        state: &mut Self::State,
    ) -> TouchResult<Self::FocusTree> {
        self.0
            .handle_touch(touch, context, &mut render_tree.0, captures, state)
    }
}

impl<T: AnimatedJoin> AnimatedJoin for BoxedNode<T> {
    fn join_from(&mut self, source: &Self, domain: &AnimationDomain) {
        self.0.join_from(&source.0, domain);
    }
}

impl<T: IntrinsicShape> IntrinsicShape for BoxedNode<T> {
    fn content_shape(&self) -> ContentShape {
        self.0.content_shape()
    }
}

impl<C, T: Render<C>> Render<C> for BoxedNode<T> {
    fn render(&self, render_target: &mut impl RenderTarget<ColorFormat = C>, style: &C) {
        self.0.render(render_target, style);
    }

    fn render_animated(
        render_target: &mut impl RenderTarget<ColorFormat = C>,
        source: &Self,
        target: &Self,
        style: &C,
        domain: &AnimationDomain,
    ) {
        T::render_animated(render_target, &source.0, &target.0, style, domain);
    }
}
