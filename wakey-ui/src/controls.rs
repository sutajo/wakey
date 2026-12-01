//! The pages' own controls, as the page files had them: the sound page's
//! `Segment`, the settings' `TabBar`, the name page's `Key`, the alarm
//! page's `CardRow`.

use crate::color::Color;
use crate::font::INTER_40;
use crate::icon::{IconKind, icon};
use crate::label::{Align, label};
use crate::pointer::{Gesture, Pointer};
use crate::theme::{ACCENT_DARK, OUTLINE, SURFACE, SURFACE_PRESSED, TEXT, TEXT_DIM, TEXT_FAINT};
use buoyant::if_view;
use buoyant::view::prelude::*;
use core::time::Duration;

/// The indices the lists here go through (at most this many items).
static INDICES: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

/// A [`segment`]'s drag, kept in the page's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SegmentDrag {
    pressed_x: i32,
    x: i32,
    /// The finger moved more than 12 px: the highlight follows it.
    dragging: bool,
}

impl SegmentDrag {
    /// A touch on a segment of `items` items, `width` wide, `selected`
    /// shown: the item chosen, if another than `selected`. A tap picks the
    /// item under it; a drag, the item nearer the highlight on release.
    pub fn gesture(
        &mut self,
        g: Gesture,
        items: usize,
        width: u32,
        selected: usize,
    ) -> Option<usize> {
        let n = items.max(1) as i32;
        let item_w = width as f32 / n as f32;
        let choose = |i: i32| {
            let i = i.clamp(0, n - 1) as usize;
            (i != selected).then_some(i)
        };
        match g {
            Gesture::Down(p) => {
                *self = Self {
                    pressed_x: p.x,
                    x: p.x,
                    dragging: false,
                };
                None
            }
            Gesture::Move(p) => {
                self.x = p.x;
                if (self.x - self.pressed_x).abs() > 12 {
                    self.dragging = true;
                }
                None
            }
            Gesture::Up(p) => {
                self.x = p.x;
                if self.dragging {
                    self.dragging = false;
                    choose((self.drag_x(width, n, selected) / item_w).round() as i32)
                } else {
                    choose((p.x as f32 / item_w).floor() as i32)
                }
            }
            Gesture::Cancel => {
                self.dragging = false;
                None
            }
        }
    }

    /// Where the highlight is while dragged.
    fn drag_x(&self, width: u32, n: i32, selected: usize) -> f32 {
        let item_w = width as f32 / n as f32;
        (selected as f32 * item_w + (self.x - self.pressed_x) as f32)
            .clamp(0.0, width as f32 - item_w)
    }
}

/// A segmented control (Files | TIDAL), `width` × 88: the highlight under
/// the item `selected`, following a finger that drags it (straight under
/// it) and sliding to its place otherwise (180 ms, ease-out). Pressed, the
/// whole bar lights up. Touches go to `on` (which calls
/// [`SegmentDrag::gesture`]).
pub fn segment<S, F>(
    items: Vec<String>,
    selected: usize,
    width: u32,
    drag: SegmentDrag,
    on: F,
) -> impl View<Color, S> + use<S, F>
where
    F: Fn(&mut S, Gesture),
{
    let n = items.len().clamp(1, 4);
    let item_w = width as f32 / n as f32;
    let x = if drag.dragging {
        drag.drag_x(width, n as i32, selected)
    } else {
        selected as f32 * item_w
    }
    .round() as i32;
    let ms = if drag.dragging { 0 } else { 180 };
    let item_w = item_w.round() as u32;
    Pointer::new(
        move |s: &mut S, g, _| on(s, g),
        move |held| {
            let items = items.clone();
            ZStack::new((
                RoundedRectangle::new(44).foreground_color(if held {
                    SURFACE_PRESSED
                } else {
                    SURFACE
                }),
                RoundedRectangle::new(44)
                    .foreground_color(ACCENT_DARK)
                    .frame_sized(item_w, 88)
                    .offset(x, 0)
                    .animated(Animation::ease_out(Duration::from_millis(ms)), x),
                ForEach::<4>::new_horizontal(&INDICES[..n], move |&i: &usize| {
                    label(
                        items[i].clone(),
                        &INTER_40,
                        if i == selected { TEXT } else { TEXT_DIM },
                    )
                    .centered_in(item_w, 88)
                }),
            ))
            .with_alignment(Alignment::TopLeading)
            .frame_sized(width, 88)
        },
    )
}

/// The settings' vertical tabs, `width` wide: 88 px items 12 px apart, the
/// highlight under `selected` sliding there (180 ms, ease-out); a tap on
/// another tab chooses it.
pub fn tab_bar<S, A>(
    items: Vec<String>,
    selected: usize,
    width: u32,
    action: A,
) -> impl View<Color, S> + use<S, A>
where
    A: Fn(&mut S, usize) + Clone,
{
    const ITEM_H: u32 = 88;
    const PITCH: i32 = ITEM_H as i32 + 12;
    let n = items.len().min(INDICES.len());
    ZStack::new((
        RoundedRectangle::new(44)
            .foreground_color(ACCENT_DARK)
            .frame_sized(width, ITEM_H)
            .offset(0, selected as i32 * PITCH)
            .animated(Animation::ease_out(Duration::from_millis(180)), selected),
        ForEach::<8>::new_vertical(&INDICES[..n], move |&i: &usize| {
            let action = action.clone();
            let text = crate::text::elide(&INTER_40, &items[i], width - 80).into_owned();
            let chosen = i == selected;
            Button::new(
                move |s: &mut S| {
                    if !chosen {
                        action(s, i);
                    }
                },
                move |state| {
                    let background = if state.is_pressed() && !chosen {
                        SURFACE
                    } else {
                        Color::TRANSPARENT
                    };
                    ZStack::new((
                        RoundedRectangle::new(44).foreground_color(background),
                        label(
                            text.clone(),
                            &INTER_40,
                            if chosen { TEXT } else { TEXT_DIM },
                        )
                        .size(Some(width - 80), Some(ITEM_H))
                        .align(Align::Start, Align::Center)
                        .offset(40, 0),
                    ))
                    .with_alignment(Alignment::TopLeading)
                    .frame_sized(width, ITEM_H)
                },
            )
        })
        .with_spacing(12),
    ))
    .with_alignment(Alignment::TopLeading)
}

/// A keyboard key, `width` × 88 (100, or the space bar's): a character,
/// or an icon (shift, backspace). Acts when touched. `active`: amber (shift
/// on).
pub fn key<S, A>(
    text: String,
    icon_kind: Option<IconKind>,
    active: bool,
    width: u32,
    action: A,
) -> impl View<Color, S> + use<S, A>
where
    A: Fn(&mut S),
{
    Button::new(action, move |state| {
        let background = if state.is_pressed() {
            OUTLINE
        } else if active {
            ACCENT_DARK
        } else {
            SURFACE
        };
        ZStack::new((
            RoundedRectangle::new(16).foreground_color(background),
            if_view!((icon_kind.is_some()) {
                icon(icon_kind.unwrap_or(IconKind::Plus), 36).foreground_color(TEXT)
            } else {
                label(text.clone(), &INTER_40, TEXT).centered_in(width, 88)
            }),
        ))
        .frame_sized(width, 88)
    })
    .acting_on_press()
}

/// A row of the alarm page's card, as wide as offered and `height` high
/// (112, or 160 for the sound): its label left, a "›" right, both in the
/// middle of the height; what `content` builds over it (the page places
/// that); acts when touched.
pub fn card_row<S, A, C, V>(
    text: String,
    height: u32,
    action: A,
    content: C,
) -> impl View<Color, S> + use<S, A, C, V>
where
    A: Fn(&mut S),
    C: Fn() -> V,
    V: View<Color, S>,
{
    Button::new(action, move |state| {
        let background = if state.is_pressed() {
            SURFACE
        } else {
            Color::TRANSPARENT
        };
        ZStack::new((
            RoundedRectangle::new(28).foreground_color(background),
            label(text.clone(), &INTER_40, TEXT)
                .size(None, Some(height))
                .align(Align::Start, Align::Center)
                .padding(Edges::Leading, 32)
                .flex_frame()
                .with_infinite_max_width()
                .with_horizontal_alignment(HorizontalAlignment::Leading),
            icon(IconKind::Forward, 32)
                .foreground_color(TEXT_FAINT)
                .padding(Edges::Trailing, 32)
                .flex_frame()
                .with_infinite_max_width()
                .with_horizontal_alignment(HorizontalAlignment::Trailing),
            content(),
        ))
        .frame()
        .with_height(height)
    })
    .acting_on_press()
}
