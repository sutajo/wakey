//! The controls the pages are built from, as `firmware/ui/wakey/theme.slint`
//! had them: sizes, colours, pressed looks and animations.
//!
//! Each is a buoyant view over the page's state `S`; what a control does
//! is a closure on `&mut S` (the page pushes an action there for the app).

use crate::color::Color;
use crate::font::{INTER_30, INTER_40};
use crate::icon::{IconKind, icon, icon_shifted};
use crate::label::{Align, label};
use crate::pointer::{Gesture, Pointer};
use crate::theme::{
    ACCENT, ACCENT_DARK, DANGER, SURFACE, SURFACE_PRESSED, TEXT, TEXT_DIM, TEXT_FAINT,
};
use buoyant::if_view;
use buoyant::view::prelude::*;
use core::time::Duration;

/// What a [`button`] is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Normal,
    /// Amber: the page's main action.
    Primary,
    /// Text only.
    Ghost,
    /// Red: deletes.
    Danger,
}

/// A text button, `width` × 88, with an optional icon left of the text, the
/// two centred. Disabled: still a button (grey, its text faint), not bare
/// text, and touches do nothing. With `on_press` it acts when touched, not
/// when released (buttons that change the page).
pub fn button<S, A>(
    text: String,
    kind: ButtonKind,
    enabled: bool,
    icon_kind: Option<IconKind>,
    on_press: bool,
    width: u32,
    action: A,
) -> impl View<Color, S> + use<S, A>
where
    A: Fn(&mut S),
{
    // An odd space beside icon and text puts them on a half pixel in
    // Slint's layout: the text's glyphs snap to whole pixels, the icon's
    // path is drawn there (`icon_shifted`).
    let content = icon_kind.map_or(0, |_| 36 + 16) + INTER_40.width(&text);
    let half = width.saturating_sub(content) % 2 == 1;
    let b = Button::new(
        move |s: &mut S| {
            if enabled {
                action(s);
            }
        },
        move |state| {
            let pressed = state.is_pressed() && enabled;
            let background = match kind {
                ButtonKind::Ghost if pressed => SURFACE,
                ButtonKind::Ghost => Color::TRANSPARENT,
                _ if !enabled => SURFACE,
                _ if pressed => SURFACE_PRESSED,
                ButtonKind::Primary => ACCENT_DARK,
                ButtonKind::Danger => DANGER,
                ButtonKind::Normal => SURFACE,
            };
            let fg = if !enabled {
                TEXT_FAINT
            } else if kind == ButtonKind::Ghost {
                TEXT_DIM
            } else {
                TEXT
            };
            ZStack::new((
                RoundedRectangle::new(44).foreground_color(background),
                HStack::new((
                    icon_kind.map(|k| icon_shifted(k, 36, half, false).foreground_color(fg)),
                    label(text.clone(), &INTER_40, fg)
                        .size(None, Some(88))
                        .align(Align::Start, Align::Center),
                ))
                .with_spacing(16),
            ))
            .frame_sized(width, 88)
        },
    );
    if on_press { b.acting_on_press() } else { b }
}

/// "‹ Clock": back to the previous page, top left; as wide as offered.
/// Acts when touched (it always changes the page).
pub fn back_button<S, A>(text: String, action: A) -> impl View<Color, S> + use<S, A>
where
    A: Fn(&mut S),
{
    Button::new(action, move |state| {
        let background = if state.is_pressed() {
            SURFACE
        } else {
            Color::TRANSPARENT
        };
        ZStack::new((
            RoundedRectangle::new(44).foreground_color(background),
            HStack::new((
                icon(IconKind::Back, 40).foreground_color(TEXT_DIM),
                label(text.clone(), &INTER_40, TEXT_DIM)
                    .size(None, Some(88))
                    .align(Align::Start, Align::Center),
            ))
            .with_spacing(8)
            .padding(Edges::Leading, 16)
            .flex_frame()
            .with_infinite_max_width()
            .with_horizontal_alignment(HorizontalAlignment::Leading),
        ))
        .frame()
        .with_height(88)
    })
    .acting_on_press()
}

/// A round weekday chip, `size` across (76, or as the page fits them); its
/// colour follows `on` over 120 ms. The owner flips `on` in `action`.
pub fn chip<S, A>(text: String, on: bool, size: u32, action: A) -> impl View<Color, S> + use<S, A>
where
    A: Fn(&mut S),
{
    Button::new(action, move |state| {
        let pressed = state.is_pressed();
        let background = if pressed {
            SURFACE_PRESSED
        } else if on {
            ACCENT_DARK
        } else {
            SURFACE
        };
        ZStack::new((
            Circle
                .foreground_color(background)
                .animated(Animation::linear(Duration::from_millis(120)), (on, pressed)),
            label(text.clone(), &INTER_30, if on { TEXT } else { TEXT_DIM })
                .centered_in(size, size),
        ))
        .frame_sized(size, size)
    })
}

/// An on/off switch, 128 × 72. `animated`: the knob slides and the colours
/// change over 200 ms (off: at once, for a view reused for several rows).
/// `touchable` off: touches pass to the owner (the alarm list).
pub fn switch<S, A>(
    on: bool,
    animated: bool,
    touchable: bool,
    action: A,
) -> impl View<Color, S> + use<S, A>
where
    A: Fn(&mut S),
{
    let ms = if animated { 200 } else { 0 };
    let track = move || {
        ZStack::new((
            Capsule
                .foreground_color(if on { ACCENT_DARK } else { SURFACE })
                .animated(Animation::linear(Duration::from_millis(ms)), on),
            Circle
                .foreground_color(if on { ACCENT } else { TEXT_DIM })
                .frame_sized(56, 56)
                .offset(if on { 64 } else { 8 }, 8)
                .animated(Animation::ease_in_out(Duration::from_millis(ms)), on),
        ))
        .with_alignment(Alignment::TopLeading)
        .frame_sized(128, 72)
    };
    if_view!((touchable) {
        Button::new(action, move |_| track())
    } else {
        track()
    })
}

/// Volume as five rising bars (`level` 0–5), 55 × 28.
pub fn volume_bars<S>(level: u8) -> impl View<Color, S> + use<S> {
    let bar = move |i: u8| {
        RoundedRectangle::new(2)
            .foreground_color(if i < level { TEXT } else { TEXT_FAINT })
            .frame_sized(7, 8 + 5 * u32::from(i))
    };
    HStack::new((bar(0), bar(1), bar(2), bar(3), bar(4)))
        .with_spacing(5)
        .with_alignment(VerticalAlignment::Bottom)
        .frame_sized(55, 28)
        .with_alignment(Alignment::BottomLeading)
}

/// The indices [`pills`] goes through (it shows at most this many).
static PILL_INDICES: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

/// A row of pills (104 × 88 each, 12 px apart), one `selected`; `action`
/// gets the index of the one touched. As high as a button: smaller targets
/// get missed.
pub fn pills<S, A>(
    items: Vec<String>,
    selected: usize,
    action: A,
) -> impl View<Color, S> + use<S, A>
where
    A: Fn(&mut S, usize) + Clone,
{
    let n = items.len().min(PILL_INDICES.len());
    ForEach::<8>::new_horizontal(&PILL_INDICES[..n], move |&i: &usize| {
        let action = action.clone();
        let text = items[i].clone();
        let chosen = i == selected;
        Button::new(
            move |s: &mut S| action(s, i),
            move |state| {
                let background = if state.is_pressed() {
                    SURFACE_PRESSED
                } else if chosen {
                    ACCENT_DARK
                } else {
                    SURFACE
                };
                ZStack::new((
                    RoundedRectangle::new(44).foreground_color(background),
                    label(
                        text.clone(),
                        &INTER_30,
                        if chosen { TEXT } else { TEXT_DIM },
                    )
                    .centered_in(104, 88),
                ))
                .frame_sized(104, 88)
            },
        )
    })
    .with_spacing(12)
}

/// A horizontal slider, `width` × 72, from `minimum` to 100. Touching or
/// dragging sets the value under the finger: `action` gets each new one.
pub fn slider<S, A>(
    value: u8,
    minimum: u8,
    width: u32,
    action: A,
) -> impl View<Color, S> + use<S, A>
where
    A: Fn(&mut S, u8),
{
    const KNOB: i32 = 64;
    let span = width as i32 - KNOB;
    // Lengths as Slint has them (fractional), rounded to pixels.
    let at = move |v: u8| (span as f32 * f32::from(v) / 100.0).round() as i32;
    let value_at = move |x: i32| -> u8 {
        let t = ((x - KNOB / 2) as f32 / span as f32).clamp(0.0, 1.0);
        ((t * 100.0).round() as u8).max(minimum)
    };
    Pointer::new(
        move |s: &mut S, g: Gesture, _| {
            if let Gesture::Down(p) | Gesture::Move(p) = g {
                let v = value_at(p.x);
                if v != value {
                    action(s, v);
                }
            }
        },
        move |held| {
            let knob = if held {
                ACCENT_DARK.brighter(0.25)
            } else {
                ACCENT_DARK
            };
            let fill = (f32::from(KNOB as u8) / 2.0 + span as f32 * f32::from(value) / 100.0)
                .round() as u32;
            ZStack::new((
                RoundedRectangle::new(6)
                    .foreground_color(SURFACE)
                    .frame_sized(width, 12)
                    .offset(0, 30),
                RoundedRectangle::new(6)
                    .foreground_color(TEXT_DIM.darker(0.3))
                    .frame_sized(fill, 12)
                    .offset(0, 30),
                Circle
                    .foreground_color(knob)
                    .frame_sized(KNOB as u32, KNOB as u32)
                    .offset(at(value), 4),
            ))
            .with_alignment(Alignment::TopLeading)
            .frame_sized(width, 72)
            .with_alignment(Alignment::TopLeading)
        },
    )
}

/// One line of text in a `width × height` box that scrolls when it is
/// wider: endlessly at 40 px/s to the left, its end joined to its start by
/// a dot. Where it is follows `time_ms` (a clock the page advances while
/// the text is seen). Text that fits stays still.
pub fn marquee<S>(
    text: String,
    font: &'static crate::font::PrerenderedFont,
    color: Color,
    width: u32,
    height: u32,
    time_ms: u32,
) -> impl View<Color, S> + use<S> {
    const GAP: u32 = 10;
    let text_width = font.width(&text);
    let scrolls = text_width > width;
    let period = text_width + GAP + font.advance_of('·') + GAP;
    let offset = if scrolls {
        (time_ms as f32 * 0.04) % period.max(1) as f32
    } else {
        0.0
    };
    let x = |at: u32| (at as f32 - offset).round() as i32;
    let line = move |s: String| {
        label(s, font, color)
            .size(None, Some(height))
            .align(Align::Start, Align::Center)
    };
    ZStack::new((
        line(text.clone()).offset(x(0), 0),
        if_view!((scrolls) {
            ZStack::new((
                line("·".into()).offset(x(text_width + GAP), 0),
                line(text).offset(x(period), 0),
            ))
            .with_alignment(Alignment::Leading)
        }),
    ))
    .with_alignment(Alignment::Leading)
    .frame_sized(width, height)
    .with_alignment(Alignment::Leading)
    .clipped()
}
