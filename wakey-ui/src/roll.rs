//! Text that rolls when it changes (`theme.slint`'s `Roll`): the old text
//! moves up and out of its box, the new one comes up from below, over
//! 400 ms with a cubic ease-out, clipped to the box so only it repaints.
//! The clock's digits are one each, so only a digit that changes rolls.
//!
//! The view keeps the text it showed (its state) and when it changed (the
//! app time); drawing follows the app time, so nothing needs a timer.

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
use core::time::Duration;
use embedded_touch::Touch;

/// How long a roll takes.
pub const DURATION: Duration = Duration::from_millis(400);

/// The view.
#[derive(Clone, Debug, PartialEq)]
pub struct Roll {
    text: String,
    font: &'static PrerenderedFont,
    color: Color,
    width: Option<u32>,
    height: u32,
    align: HorizontalTextAlignment,
}

/// `text` in `font`, `height` px high, as wide as the text (its natural
/// width; [`Roll::width`] sets one), left-aligned in it.
pub fn roll(text: String, font: &'static PrerenderedFont, height: u32) -> Roll {
    Roll {
        text,
        font,
        color: crate::theme::TEXT,
        width: None,
        height,
        align: HorizontalTextAlignment::Leading,
    }
}

impl Roll {
    #[must_use]
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    #[must_use]
    pub fn width(mut self, width: u32) -> Self {
        self.width = Some(width);
        self
    }

    #[must_use]
    pub fn align(mut self, align: HorizontalTextAlignment) -> Self {
        self.align = align;
        self
    }
}

/// What the view remembers between rebuilds.
#[derive(Debug, Default)]
pub struct RollState {
    shown: String,
    old: String,
    started: Option<Duration>,
}

/// The render node: both texts and when the roll started.
#[derive(Clone, Debug, PartialEq)]
pub struct RollNode {
    origin: Point,
    size: Size,
    old: String,
    new: String,
    started: Option<Duration>,
    font: &'static PrerenderedFont,
    color: Color,
    align: HorizontalTextAlignment,
}

impl ViewMarker for Roll {
    type Renderables = RollNode;
    type Transition = Opacity;
}

impl<Captures: ?Sized> ViewLayout<Captures> for Roll {
    type State = RollState;
    type Sublayout = Dimensions;
    type FocusTree = ();

    fn transition(&self) -> Self::Transition {
        Opacity
    }

    fn build_state(&self, _captures: &mut Captures) -> Self::State {
        RollState {
            shown: self.text.clone(),
            ..RollState::default()
        }
    }

    fn layout(
        &self,
        _offer: &ProposedDimensions,
        _env: &impl LayoutEnvironment,
        _captures: &mut Captures,
        _state: &mut Self::State,
    ) -> ResolvedLayout<Self::Sublayout> {
        let width = self.width.unwrap_or_else(|| self.font.width(&self.text));
        let size: Dimensions = Size::new(width, self.height).into();
        ResolvedLayout {
            sublayouts: size,
            resolved_size: size,
        }
    }

    fn render_tree(
        &self,
        layout: &Self::Sublayout,
        origin: Point,
        env: &impl LayoutEnvironment,
        _captures: &mut Captures,
        state: &mut Self::State,
    ) -> Self::Renderables {
        if state.shown != self.text {
            state.old = core::mem::replace(&mut state.shown, self.text.clone());
            state.started = Some(env.app_time());
        }
        RollNode {
            origin,
            size: (*layout).into(),
            old: state.old.clone(),
            new: state.shown.clone(),
            started: state.started,
            font: self.font,
            color: self.color,
            align: self.align,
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

impl AnimatedJoin for RollNode {
    fn join_from(&mut self, source: &Self, domain: &AnimationDomain) {
        self.origin = Point::interpolate(source.origin, self.origin, domain.factor);
        let w = u32::interpolate(source.size.width, self.size.width, domain.factor);
        self.size = Size::new(w, self.size.height);
    }
}

impl IntrinsicShape for RollNode {
    fn content_shape(&self) -> ContentShape {
        Rectangle::new(self.origin, self.size).into()
    }
}

impl RollNode {
    /// The roll's progress at `now`, eased (1: done or not rolling).
    fn progress(&self, now: Duration) -> f32 {
        let Some(started) = self.started else {
            return 1.0;
        };
        let t = (now.saturating_sub(started).as_secs_f32() / DURATION.as_secs_f32()).min(1.0);
        1.0 - (1.0 - t).powi(3)
    }

    fn draw(&self, target: &mut impl RenderTarget<ColorFormat = Color>, e: f32) {
        let h = self.size.height as i32;
        let metrics = self.font.vertical_metrics();
        let line = metrics.line_height() as i32;
        // Centred in the box as Slint's `vertical-alignment: center`: half the
        // box less half the line, each in whole pixels.
        let y0 = self.origin.y + h / 2 - line / 2;
        let clip = Rectangle::new(self.origin, self.size);
        let text = |s: &str, dy: i32| buoyant::render::Text {
            origin: Point::new(self.origin.x, y0 + dy),
            size: (self.size.width as u16, line as u16),
            font: self.font,
            text: s.to_owned(),
            attributes: (),
            alignment: self.align,
            max_lines: 1,
            wrap: WrapStrategy::Word,
        };
        target.with_layer(
            |l| l.clip(&clip),
            |t| {
                if e < 1.0 {
                    text(&self.old, -(e * h as f32).round() as i32).render(t, &self.color);
                }
                text(&self.new, ((1.0 - e) * h as f32).round() as i32).render(t, &self.color);
            },
        );
    }
}

impl Render<Color> for RollNode {
    fn render(&self, target: &mut impl RenderTarget<ColorFormat = Color>, _style: &Color) {
        self.draw(target, 1.0);
    }

    fn render_animated(
        target: &mut impl RenderTarget<ColorFormat = Color>,
        source: &Self,
        to: &Self,
        _style: &Color,
        domain: &AnimationDomain,
    ) {
        let mut node = to.clone();
        node.join_from(source, domain);
        let e = node.progress(domain.app_time);
        if e < 1.0 {
            target.report_active_animation();
        }
        node.draw(target, e);
    }
}
