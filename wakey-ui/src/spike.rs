//! Step 0 of the migration (go/no-go): a clock-like page and a keyboard-
//! sized page, and the sky's line fill, to measure buoyant with this
//! crate's renderer on the device ([`Scene`] records and diffs them).

use crate::color::Color;
use crate::font::{INTER_40, INTER_280};
pub use crate::scene::{HEIGHT, Scene, WIDTH};
use buoyant::view::prelude::*;

const TEXT: Color = Color::hex(0xF2F2F7);
const TEXT_DIM: Color = Color::hex(0xA0A4AE);
const SURFACE: Color = Color::hex(0x2C2E36);
const ACCENT: Color = Color::hex(0xFFB340);

/// What the clock page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClockState {
    pub time: String,
    pub seconds: String,
    pub date: String,
}

/// HH:MM at 280 px, the seconds and the date at 40 px, over the sky (the
/// sky is the line's background, drawn before the view).
pub fn clock_view(s: &ClockState) -> impl View<Color, ClockState> + use<> {
    VStack::new((
        HStack::new((
            Text::new(s.time.clone(), &INTER_280).foreground_color(TEXT),
            // A fixed width: a changing one would move HH:MM (centred).
            Text::new(s.seconds.clone(), &INTER_40)
                .foreground_color(TEXT_DIM)
                .frame_sized(64, 56),
        ))
        .with_alignment(VerticalAlignment::Bottom)
        .with_spacing(16),
        Text::new(s.date.clone(), &INTER_40).foreground_color(TEXT),
        HStack::new((
            Circle.foreground_color(ACCENT).frame_sized(24, 24),
            Text::new("07:30", &INTER_40).foreground_color(TEXT),
        ))
        .with_spacing(12),
    ))
    .with_spacing(8)
    .flex_frame()
    .with_infinite_max_width()
    .with_infinite_max_height()
}

/// The keyboard page's state: what was typed, and a key shown held (for
/// the measurements).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyboardState {
    pub pressed: Option<&'static str>,
    pub typed: String,
}

static ROW_1: [&str; 11] = ["q", "w", "e", "r", "t", "z", "u", "i", "o", "p", "-"];
static ROW_2: [&str; 11] = ["a", "s", "d", "f", "g", "h", "j", "k", "l", "'", "."];
static ROW_3: [&str; 9] = ["^", "y", "x", "c", "v", "b", "n", "m", "<"];

/// A key that types its label (`<`: backspace).
fn typing_key(label: &'static str, held: bool) -> impl View<Color, KeyboardState> + use<> {
    crate::controls::key(
        label.into(),
        None,
        held,
        100,
        move |s: &mut KeyboardState| {
            if label == "<" {
                s.typed.pop();
            } else {
                s.typed.push_str(label);
            }
        },
    )
}

fn key_row<const N: usize>(
    keys: &'static [&'static str; N],
    pressed: Option<&'static str>,
) -> impl View<Color, KeyboardState> + use<N> {
    ForEach::<N>::new_horizontal(keys, move |k: &&'static str| {
        typing_key(k, pressed == Some(*k))
    })
    .with_spacing(10)
}

/// A text field and three rows of keys plus a bottom row: about the name
/// page's 35 items. The keys type into the field.
pub fn keyboard_view(s: &KeyboardState) -> impl View<Color, KeyboardState> + use<> {
    let (field, color) = if s.typed.is_empty() {
        ("Wake up".to_owned(), TEXT_DIM)
    } else {
        (s.typed.clone(), TEXT)
    };
    VStack::new((
        ZStack::new((
            RoundedRectangle::new(28).foreground_color(SURFACE),
            Text::new(field, &INTER_40).foreground_color(color),
        ))
        .frame_sized(1000, 96),
        key_row(&ROW_1, s.pressed),
        key_row(&ROW_2, s.pressed),
        key_row(&ROW_3, s.pressed),
        HStack::new((
            typing_key("123", s.pressed == Some("123")),
            crate::controls::key("space".into(), None, false, 540, |s: &mut KeyboardState| {
                s.typed.push(' ');
            }),
            crate::controls::key(
                "Done".into(),
                None,
                s.pressed == Some("Done"),
                100,
                |s: &mut KeyboardState| {
                    s.typed.clear();
                },
            ),
        ))
        .with_spacing(10),
    ))
    .with_spacing(12)
    .flex_frame()
    .with_infinite_max_width()
    .with_infinite_max_height()
    .background_color(crate::theme::BACKGROUND, Rectangle)
}

/// The night sky's colours from top to bottom (`wakey_core::sky`'s five
/// stops, as the clock page's gradient has them).
const SKY: [Color; 5] = [
    Color::hex(0x0B1026),
    Color::hex(0x14204A),
    Color::hex(0x1E3268),
    Color::hex(0x2E4A86),
    Color::hex(0x41639E),
];

/// 4 × 4 Bayer thresholds, 0–15.
const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Fills `px` (line `y`, pixels from `x0` on) with the sky, dithered to
/// RGB565 so the gradient shows no bands: four pixels' worth of pattern,
/// then copied, as Wakey's patched Slint did.
pub fn sky_line(y: i32, x0: i32, px: &mut [u16]) {
    let t = (y.clamp(0, HEIGHT as i32 - 1) as u32 * 4 * 256) / HEIGHT; // 0..1024
    let (i, f) = ((t >> 8) as usize, (t & 0xFF) as u8);
    let c = buoyant::primitives::Interpolate::interpolate(SKY[i], SKY[(i + 1).min(4)], f);
    let row = &BAYER[(y & 3) as usize];
    let mut pattern = [0u16; 4];
    for (k, p) in pattern.iter_mut().enumerate() {
        let d = u16::from(row[(x0 as usize + k) & 3]);
        // The threshold, scaled to each channel's lost bits (3, 2, 3).
        let ch = |v: u8, lost: u16| (u16::from(v) + (d << lost >> 4)).min(255) >> lost;
        *p = ch(c.r, 3) << 11 | ch(c.g, 2) << 5 | ch(c.b, 3);
    }
    for (k, p) in px.iter_mut().enumerate() {
        *p = pattern[k & 3];
    }
}
