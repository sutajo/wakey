//! The alarm's name, typed on an on-screen keyboard (`name_page.slint`):
//! the language's letters, a second layer with digits and punctuation.
//! Keys report to the app ([`NameAction`]), which edits the text and limits
//! its length; the layer switch is the page's own.
//!
//! ```text
//! ┌ Cancel ──────────────────────────────────────────── Done ┐
//! │ [ Work|                                                ] │
//! │    q  w  e  r  t  y  u  i  o  p                          │
//! │      a  s  d  f  g  h  j  k  l                           │
//! │  ⇧     z  x  c  v  b  n  m      ⌫                        │
//! │  123  [             Space             ]  -               │
//! └──────────────────────────────────────────────────────────┘
//! ```

use crate::color::Color;
use crate::controls::key;
use crate::font::INTER_40;
use crate::icon::IconKind;
use crate::label::{Align, label};
use crate::theme::{ACCENT, BACKGROUND, CARD, TEXT, TEXT_FAINT};
use crate::widgets::{ButtonKind, button};
use buoyant::if_view;
use buoyant::view::prelude::*;

/// What a key did, for the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameAction {
    Key(String),
    Backspace,
    ToggleShift,
    Done,
    Cancel,
}

/// The page's fixed words, in the language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NameLabels {
    pub cancel: String,
    pub done: String,
    pub hint: String,
    pub space: String,
}

/// What the page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NameState {
    /// The name as typed so far (the app's).
    pub text: String,
    /// The next letter is a capital (the app's: an empty name, or the
    /// shift key; off again after the next key).
    pub shift: bool,
    /// Digits and punctuation instead of letters (the page's own).
    pub numbers: bool,
    /// The language's keyboard rows (11, 11 and 8 keys at most).
    pub keys_lower: Vec<Vec<String>>,
    pub keys_upper: Vec<Vec<String>>,
    pub labels: NameLabels,
    /// What the keys did since the app last looked.
    pub actions: Vec<NameAction>,
}

/// The digits layer.
const DIGITS: [&[&str]; 3] = [
    &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "/"],
    &["-", ":", ";", "(", ")", "&", "@", "\"", ".", ",", "'"],
    &["!", "?", "+", "=", "#", "*", "%", "_"],
];

/// Key pitch.
const PITCH: i32 = 108;
/// The places in rows 1–2 and in row 3.
const WIDE_ROW: usize = 11;
const SHORT_ROW: usize = 8;
static INDICES: [usize; WIDE_ROW] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

/// The keys of row `r` as shown.
fn row(s: &NameState, r: usize) -> Vec<String> {
    if s.numbers {
        DIGITS[r].iter().map(|k| (*k).to_owned()).collect()
    } else {
        let rows = if s.shift {
            &s.keys_upper
        } else {
            &s.keys_lower
        };
        rows.get(r).cloned().unwrap_or_default()
    }
}

/// A row of character keys, `places` wide, centred in them, its first
/// place at `x`.
fn key_row(
    keys: Vec<String>,
    places: usize,
    x: i32,
    y: i32,
) -> impl View<Color, NameState> + use<> {
    let n = keys.len().min(places);
    // Slint: x + (places − n) · pitch / 2 (a length, rounded when drawn).
    let x0 = x + ((places - n) as f32 * PITCH as f32 / 2.0).round() as i32;
    ForEach::<WIDE_ROW>::new_horizontal(&INDICES[..n], move |&i: &usize| {
        let label = keys[i].clone();
        key(label.clone(), None, false, 100, move |s: &mut NameState| {
            s.actions.push(NameAction::Key(label.clone()));
        })
    })
    .with_spacing((PITCH - 100) as u32)
    .offset(x0, y)
}

/// The field: the text, a cursor at its end, the hint while it is empty.
fn field(s: &NameState) -> impl View<Color, NameState> + use<> {
    let text = s.text.clone();
    let empty = text.is_empty();
    let hint = s.labels.hint.clone();
    ZStack::new((
        RoundedRectangle::new(28).foreground_color(CARD),
        HStack::new((
            label(text, &INTER_40, TEXT)
                .size(None, Some(100))
                .align(Align::Start, Align::Center),
            // The cursor: 4 × 48, centred: 26 px from the field's top.
            Rectangle.foreground_color(ACCENT).frame_sized(4, 48),
            if_view!((empty) {
                label(hint, &INTER_40, TEXT_FAINT)
                    .size(None, Some(100))
                    .align(Align::Start, Align::Center)
            }),
        ))
        .with_spacing(4)
        .padding(Edges::Horizontal, 32)
        .flex_frame()
        .with_infinite_max_width()
        .with_horizontal_alignment(HorizontalAlignment::Leading),
    ))
    .frame_sized(crate::scene::WIDTH - 100, 100)
    .offset(50, 124)
}

/// The page.
pub fn view(s: &NameState) -> impl View<Color, NameState> + use<> {
    let w = crate::scene::WIDTH as i32;
    let numbers = s.numbers;
    let shift_on = s.shift && !numbers;
    let space = s.labels.space.clone();
    ZStack::new((
        Rectangle.foreground_color(BACKGROUND),
        ZStack::new((
            button(
                s.labels.cancel.clone(),
                ButtonKind::Ghost,
                true,
                None,
                true,
                |s: &mut NameState| s.actions.push(NameAction::Cancel),
            )
            .frame_sized(240, 88)
            .offset(24, 20),
            button(
                s.labels.done.clone(),
                ButtonKind::Primary,
                true,
                None,
                true,
                |s: &mut NameState| s.actions.push(NameAction::Done),
            )
            .frame_sized(240, 88)
            .offset(w - 264, 20),
            field(s),
        ))
        .with_alignment(Alignment::TopLeading),
        ZStack::new((
            key_row(row(s, 0), WIDE_ROW, 50, 260),
            key_row(row(s, 1), WIDE_ROW, 50, 356),
            // Row 3: shift, eight keys, backspace.
            key(
                String::new(),
                (!numbers).then_some(IconKind::Shift),
                shift_on,
                154,
                move |s: &mut NameState| {
                    if !s.numbers {
                        s.actions.push(NameAction::ToggleShift);
                    }
                },
            )
            .offset(50, 452),
            key_row(row(s, 2), SHORT_ROW, 50 + 162, 452),
            key(
                String::new(),
                Some(IconKind::Backspace),
                false,
                (w - 100 - 162 - 8 * PITCH) as u32,
                |s: &mut NameState| s.actions.push(NameAction::Backspace),
            )
            .offset(50 + 162 + 8 * PITCH, 452),
            // Row 4: layer switch, space, dash.
            key(
                if numbers { "ABC" } else { "123" }.into(),
                None,
                false,
                154,
                |s: &mut NameState| s.numbers = !s.numbers,
            )
            .offset(50, 548),
            key(
                space,
                None,
                false,
                (w - 100 - 324) as u32,
                |s: &mut NameState| {
                    s.actions.push(NameAction::Key(" ".into()));
                },
            )
            .offset(50 + 162, 548),
            key("-".into(), None, false, 154, |s: &mut NameState| {
                s.actions.push(NameAction::Key("-".into()));
            })
            .offset(w - 50 - 154, 548),
        ))
        .with_alignment(Alignment::TopLeading),
    ))
    .with_alignment(Alignment::TopLeading)
}
