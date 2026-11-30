//! Step 0 of the migration (go/no-go): a clock-like page and a keyboard-
//! sized page, and a [`Scene`] that rebuilds, records and diffs them, to
//! measure buoyant with this crate's renderer on the device.

use crate::color::Color;
use crate::damage::{self, Region};
use crate::font::{INTER_40, INTER_280};
use crate::recorder::{DisplayList, Recorder, Rect};
use buoyant::app::{App, Tracked};
use buoyant::focus::DefaultFocus;
use buoyant::primitives::Size;
use buoyant::render::AnimatedJoin;
use buoyant::view::prelude::*;
use core::time::Duration;

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;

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

/// The keyboard page's state: which key is held, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyboardState {
    pub pressed: Option<&'static str>,
}

static ROW_1: [&str; 11] = ["q", "w", "e", "r", "t", "z", "u", "i", "o", "p", "-"];
static ROW_2: [&str; 11] = ["a", "s", "d", "f", "g", "h", "j", "k", "l", "'", "."];
static ROW_3: [&str; 9] = ["^", "y", "x", "c", "v", "b", "n", "m", "<"];

fn key(label: &'static str, pressed: bool) -> impl View<Color, KeyboardState> + use<> {
    let fill = if pressed { ACCENT } else { SURFACE };
    ZStack::new((
        RoundedRectangle::new(16).foreground_color(fill),
        Text::new(label, &INTER_40).foreground_color(TEXT),
    ))
    .frame_sized(100, 88)
}

fn key_row<const N: usize>(
    keys: &'static [&'static str; N],
    pressed: Option<&'static str>,
) -> impl View<Color, KeyboardState> + use<N> {
    ForEach::<N>::new_horizontal(keys, move |k: &&'static str| key(k, pressed == Some(*k)))
        .with_spacing(10)
}

/// A text field and three rows of keys plus a bottom row: about the name
/// page's 35 items.
pub fn keyboard_view(s: &KeyboardState) -> impl View<Color, KeyboardState> + use<> {
    VStack::new((
        ZStack::new((
            RoundedRectangle::new(28).foreground_color(SURFACE),
            Text::new("Wake up", &INTER_40).foreground_color(TEXT),
        ))
        .frame_sized(1000, 96),
        key_row(&ROW_1, s.pressed),
        key_row(&ROW_2, s.pressed),
        key_row(&ROW_3, s.pressed),
        HStack::new((
            key("123", s.pressed == Some("123")),
            ZStack::new((
                RoundedRectangle::new(16).foreground_color(SURFACE),
                Text::new("space", &INTER_40).foreground_color(TEXT_DIM),
            ))
            .frame_sized(540, 88),
            key("Done", s.pressed == Some("Done")),
        ))
        .with_spacing(10),
    ))
    .with_spacing(12)
    .flex_frame()
    .with_infinite_max_width()
    .with_infinite_max_height()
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

/// A page on buoyant, recorded frame by frame.
pub struct Scene<S, V: ViewLayout<S>, F> {
    app: App<V, S, F>,
    lists: [DisplayList; 2],
    /// Index of the last recorded frame in `lists`.
    current: usize,
    /// The previous frame's damage: with two frame buffers, the buffer
    /// drawn now last saw the screen two frames ago.
    previous: Region,
    animating: bool,
    first: bool,
}

impl<S, V, F> Scene<S, V, F>
where
    S: 'static,
    V: View<Color, S>,
    V::FocusTree: DefaultFocus,
    V::Renderables: AnimatedJoin,
    F: Fn(&S) -> V,
{
    pub fn new(state: S, view: F) -> Self {
        Self {
            app: App::new(state, Size::new(WIDTH, HEIGHT), view),
            lists: [DisplayList::default(), DisplayList::default()],
            current: 0,
            previous: Region::default(),
            animating: false,
            first: true,
        }
    }

    /// The state; changing it through the returned value rebuilds the view.
    pub fn state_mut(&mut self) -> Tracked<'_, S> {
        self.app.state_mut()
    }

    /// Lays the view out again (what a state change costs before drawing).
    pub fn rebuild(&mut self) {
        self.app.force_rebuild();
    }

    /// Whether the next frame may differ from the last one.
    pub fn needs_frame(&mut self) -> bool {
        self.first || self.animating || self.app.should_redraw()
    }

    /// Records the frame at `time` into the next display list and adds to
    /// `region` what to repaint: what changed since the last frame, and
    /// what changed in the frame before (two buffers).
    pub fn record(&mut self, time: Duration, region: &mut Region) {
        self.app.set_time(time);
        let next = 1 - self.current;
        self.lists[next].clear();
        let mut recorder = Recorder::new(&mut self.lists[next], Size::new(WIDTH, HEIGHT));
        self.app.render_animated(&mut recorder, &TEXT);
        self.animating = recorder.animating();

        let mut changed = Region::default();
        if self.first {
            changed.add(Rect::new(0, 0, WIDTH as i32, HEIGHT as i32));
            self.first = false;
        } else {
            damage::diff(&self.lists[self.current], &self.lists[next], &mut changed);
        }
        region.add_region(&changed);
        region.add_region(&self.previous);
        self.previous = changed;
        self.current = next;
    }

    /// The last recorded frame.
    pub fn list(&self) -> &DisplayList {
        &self.lists[self.current]
    }
}
