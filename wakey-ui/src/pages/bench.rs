//! The UI bench's screen (`firmware/src/bin/ui_bench.rs`): on the left a
//! clock, a line of text, the frame statistics and a dot that swings to and
//! fro (a continuous animation); the right half is the list layer's, a
//! 300-row list scrolled by touch, its rows drawn by [`track_row`].
//!
//! Slint's bench had 140 px digits and a gradient in each row's tile; here
//! the sizes `wakey-ui` pre-renders do (72, 30 px) and the tile is plain:
//! the bench measures the list's scrolling next to an animation, not the
//! look.

use crate::color::Color;
use crate::font::{INTER_30, INTER_72};
use crate::label::{Align, label};
use crate::theme::{TEXT, TEXT_DIM};
use buoyant::view::prelude::*;

/// The left half's background, and the list's (the layer fills with it).
pub const BACKGROUND: Color = Color::hex(0x101418);
pub const LIST_BACKGROUND: Color = Color::hex(0x141a20);
/// The list: the right half, rows this high.
pub const LIST_X: i32 = 640;
pub const LIST_W: u32 = 640;
pub const ROW_H: u32 = 96;

/// What the left half shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BenchState {
    /// "00:12:41"
    pub time: String,
    /// The frame statistics of the last second.
    pub stats: String,
    /// The dot's left edge.
    pub dot_x: i32,
}

/// The screen.
pub fn view(s: &BenchState) -> impl View<Color, BenchState> + use<> {
    ZStack::new((
        Rectangle.foreground_color(BACKGROUND),
        label(s.time.clone(), &INTER_72, Color::hex(0xf0f4f8))
            .centered_in(LIST_W, 96)
            .offset(0, 260),
        label(
            "Wakey · UI bench · Grüße aus Zürich".into(),
            &INTER_30,
            TEXT_DIM,
        )
        .centered_in(LIST_W, 48)
        .offset(0, 372),
        // Small, in the corner, away from the dot: its once-a-second change
        // stays a small area.
        label(s.stats.clone(), &INTER_30, Color::hex(0x66cc88))
            .size(Some(600), Some(40))
            .align(Align::Start, Align::Center)
            .offset(16, 8),
        Circle
            .foreground_color(Color::hex(0xffb020))
            .frame_sized(48, 48)
            .offset(s.dot_x, 720 - 110),
        // The list layer's half: never changes.
        Rectangle
            .foreground_color(LIST_BACKGROUND)
            .frame_sized(LIST_W, 720)
            .offset(LIST_X, 0),
    ))
    .with_alignment(Alignment::TopLeading)
}

/// One list row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackState {
    pub index: usize,
    pub title: String,
    pub artist: String,
    pub tint: Color,
}

/// A row, `LIST_W` × `ROW_H`: a tinted tile, the title and the artist.
pub fn track_row(s: &TrackState) -> impl View<Color, TrackState> + use<> {
    let background = if s.index.is_multiple_of(2) {
        Color::hex(0x182028)
    } else {
        LIST_BACKGROUND
    };
    ZStack::new((
        Rectangle.foreground_color(background),
        RoundedRectangle::new(10)
            .foreground_color(s.tint)
            .frame_sized(64, 64)
            .offset(16, 16),
        label(s.title.clone(), &INTER_30, Color::hex(0xe8eef4))
            .size(Some(LIST_W - 116), Some(40))
            .align(Align::Start, Align::Center)
            .offset(100, 10),
        label(s.artist.clone(), &INTER_30, TEXT)
            .size(Some(LIST_W - 116), Some(40))
            .align(Align::Start, Align::Center)
            .offset(100, 48),
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(LIST_W, ROW_H)
    .with_alignment(Alignment::TopLeading)
}
