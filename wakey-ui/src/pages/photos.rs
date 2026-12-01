//! The photos on the card for the clock face, as a grid of thumbnails
//! (`photo_page.slint`; from the settings' Photos tab, "Show all"). A tap
//! selects a photo or lets it go: selected ones have an amber frame inside
//! their edge. "Delete" at the top right works once one is selected, and
//! asks first.
//!
//! ```text
//! ┌ ‹ Settings ─────── 3 of 16 selected ───────── [Delete] ┐
//! │ [▣][ ][▣][ ]                                           │
//! │ [ ][▣][ ][ ]                                           │
//! └────────────────────────────────────────────────────────┘
//! ```
//!
//! The grid is the firmware's list layer's, in its mode that always shows
//! the list: one row of four tiles at a time is drawn by [`photo_row`], so
//! only that row's thumbnails are pictures in memory; this page leaves the
//! grid's area blank, the layer passes the taps on and draws the selection's
//! frames. While the question shows, the layer draws nothing.

use crate::color::Color;
use crate::custom::corners;
use crate::font::{INTER_30, INTER_40};
use crate::icon::{IconKind, icon, icon_shifted};
use crate::label::{Align, label};
use crate::picture::{self, Picture, PictureId};
use crate::text::elide;
use crate::theme::{ACCENT, ACCENT_DARK, BACKGROUND, CARD, ERROR, TEXT, TEXT_DIM};
use crate::widgets::{ButtonKind, back_button, button};
use buoyant::font::FontMetrics as _;
use buoyant::if_view;
use buoyant::view::prelude::*;

/// Where the grid is, and its tiles' shape (the list layer's too).
pub const X: i32 = 40;
pub const Y: i32 = 132;
pub const WIDTH: u32 = 1200;
pub const HEIGHT: u32 = 588;
pub const COLUMNS: usize = 4;
pub const GAP: u32 = 24;
/// 16:9, as the screen (the thumbnails' size, `wakey_core::photo`).
pub const TILE_W: u32 = (WIDTH - (COLUMNS as u32 - 1) * GAP) / COLUMNS as u32;
pub const TILE_H: u32 = 159;
/// A row of tiles and the gap below it.
pub const PITCH: u32 = TILE_H + GAP;
pub const RADIUS: u16 = 16;
/// How far a finger moves before the touch counts as a scroll.
pub const SLOP: f32 = 12.0;

/// What a tile shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TileKind {
    /// A converted photo: its thumbnail.
    #[default]
    Photo,
    /// Still being converted (`progress`).
    Preparing,
    /// Arriving by AirDrop (`progress`).
    Receiving,
    /// Could not be converted.
    Failed,
}

/// One tile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tile {
    pub kind: TileKind,
    /// The thumbnail (`Photo`), upright, `TILE_W` × `TILE_H`.
    pub picture: Option<PictureId>,
    /// The amber frame inside the edge (the list layer draws it on the
    /// device; `tools/ui-preview` draws the whole grid with it).
    pub selected: bool,
    /// The photo on the clock face now.
    pub now: bool,
    /// The file's name (`Failed`).
    pub name: String,
    /// How far it is from being shown (`Receiving`, `Preparing`), 0–1.
    pub progress: f32,
}

/// The tiles' words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TileLabels {
    pub now: String,
    pub failed: String,
}

/// One row of tiles as the list layer renders it into its ring.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhotoRow {
    pub tiles: Vec<Tile>,
    pub labels: TileLabels,
    /// Caps over a photo's rounded corners ([`corner_caps`]): top left, top
    /// right, bottom left, bottom right.
    pub caps: Option<[PictureId; 4]>,
}

/// The caps over a photo tile's rounded corners: the page background
/// outside the rounding (each pixel's share outside the circle from 4 × 4
/// samples, as the list layer's corners), registered as pictures.
pub fn corner_caps() -> [PictureId; 4] {
    let r = usize::from(RADIUS);
    let rf = r as f32;
    let cap = |mirror_x: bool, mirror_y: bool| {
        let pixels: Box<[[u8; 4]]> = (0..r * r)
            .map(|k| {
                let (x, y) = (k % r, k / r);
                let (i, j) = (
                    if mirror_x { r - 1 - x } else { x },
                    if mirror_y { r - 1 - y } else { y },
                );
                let mut n = 0u32;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let px = i as f32 + (sx as f32 + 0.5) / 4.0;
                        let py = j as f32 + (sy as f32 + 0.5) / 4.0;
                        if (rf - px).powi(2) + (rf - py).powi(2) > rf * rf {
                            n += 1;
                        }
                    }
                }
                let a = ((n * 255 + 8) / 16) as u8;
                // Premultiplied, as Slint premultiplies an RGBA image.
                let pm = |c: u8| (u16::from(c) * u16::from(a) / 255) as u8;
                [pm(BACKGROUND.r), pm(BACKGROUND.g), pm(BACKGROUND.b), a]
            })
            .collect();
        picture::insert(Picture::rgba8_premultiplied(RADIUS, RADIUS, pixels))
    };
    [
        cap(false, false),
        cap(true, false),
        cap(false, true),
        cap(true, true),
    ]
}

/// A photo being prepared, in a tile (`PreparingPhoto`): a picture
/// placeholder over how far its conversion is, filled from the left over the
/// full height; the fill follows the tile's rounded corners.
fn preparing<S>(progress: f32) -> impl View<Color, S> + use<S> {
    let w = TILE_W as f32;
    let fill = w * progress.clamp(0.0, 1.0);
    let r = f32::from(RADIUS);
    let left = r.min(fill).round() as u8;
    let right = (fill - (w - r)).clamp(0.0, r).round() as u8;
    ZStack::new((
        corners(left, right, right, left)
            .foreground_color(ACCENT_DARK)
            .frame_sized(fill.round() as u32, TILE_H),
        // Centred on a half pixel vertically (159 high), as Slint draws it.
        icon_shifted(IconKind::Photo, 56, false, (TILE_H - 56) % 2 == 1)
            .foreground_color(TEXT_DIM)
            .frame_sized(TILE_W, TILE_H),
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(TILE_W, TILE_H)
    .with_alignment(Alignment::TopLeading)
}

/// A photo that could not be converted: a red cross, the words, its name.
fn failed<S>(name: &str, labels: &TileLabels) -> impl View<Color, S> + use<S> {
    let line = INTER_30.vertical_metrics().line_height() as i32;
    let name_w = TILE_W - 32;
    ZStack::new((
        ZStack::new((
            Circle.foreground_color(ERROR),
            icon(IconKind::Cross, 30).foreground_color(TEXT),
        ))
        .frame_sized(44, 44)
        .offset(16, 16),
        label(labels.failed.clone(), &INTER_30, TEXT)
            .size(None, Some(44))
            .align(Align::Start, Align::Center)
            .offset(76, 16),
        label(
            elide(&INTER_30, name, name_w).into_owned(),
            &INTER_30,
            TEXT_DIM,
        )
        .size(Some(name_w), Some(line as u32))
        .align(Align::Start, Align::Start)
        .offset(16, TILE_H as i32 - line - 16),
    ))
    .with_alignment(Alignment::TopLeading)
}

/// One tile, `TILE_W` × `TILE_H`.
fn tile<S>(
    t: &Tile,
    labels: &TileLabels,
    caps: Option<[PictureId; 4]>,
) -> impl View<Color, S> + use<S> {
    let photo = t.kind == TileKind::Photo;
    let now = t.now.then(|| {
        let w = INTER_30.width(&labels.now) + 32;
        ZStack::new((
            RoundedRectangle::new(22).foreground_color(ACCENT),
            label(labels.now.clone(), &INTER_30, BACKGROUND).centered_in(w, 44),
        ))
        .frame_sized(w, 44)
        .offset(12, TILE_H as i32 - 44 - 12)
    });
    let bar =
        matches!(t.kind, TileKind::Preparing | TileKind::Receiving).then(|| preparing(t.progress));
    let failed = (t.kind == TileKind::Failed).then(|| failed(&t.name, labels));
    // Over a photo: its rounded corners.
    let caps = caps.filter(|_| photo).map(|[tl, tr, bl, br]| {
        let r = i32::from(RADIUS);
        let (w, h) = (TILE_W as i32, TILE_H as i32);
        ZStack::new((
            picture::view(tl),
            picture::view(tr).offset(w - r, 0),
            picture::view(bl).offset(0, h - r),
            picture::view(br).offset(w - r, h - r),
        ))
        .with_alignment(Alignment::TopLeading)
    });
    ZStack::new((
        RoundedRectangle::new(if photo { 0 } else { RADIUS }).foreground_color(CARD),
        t.picture.filter(|_| photo).map(picture::view),
        // Selected: the frame inside the edge, so the gap between two
        // selected tiles stays dark.
        t.selected.then(|| {
            RoundedRectangle::new(RADIUS)
                .stroked(6)
                .foreground_color(ACCENT)
        }),
        now,
        bar,
        failed,
        caps,
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(TILE_W, TILE_H)
    .with_alignment(Alignment::TopLeading)
}

/// [`PhotoRow`]'s view: its tiles on the page background, `WIDTH` ×
/// `PITCH`.
pub fn photo_row(s: &PhotoRow) -> impl View<Color, PhotoRow> + use<> {
    let at = |i: usize| {
        s.tiles
            .get(i)
            .map(|t| tile(t, &s.labels, s.caps).offset(i as i32 * (TILE_W + GAP) as i32, 0))
    };
    ZStack::new((
        Rectangle.foreground_color(BACKGROUND),
        at(0),
        at(1),
        at(2),
        at(3),
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(WIDTH, PITCH)
    .with_alignment(Alignment::TopLeading)
}

/// What was touched, for the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhotosAction {
    Back,
    /// "Delete": the app asks first.
    Delete,
    Cancel,
    Confirm,
}

/// The page's words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhotosLabels {
    pub settings: String,
    pub delete: String,
    pub cancel: String,
    pub photos_removed: String,
}

/// What the page shows (the grid itself is the list layer's).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhotosState {
    /// "16 photos", "3 of 16 selected".
    pub title: String,
    pub can_delete: bool,
    /// The question before deleting shows, and its text.
    pub confirming: bool,
    pub question: String,
    pub labels: PhotosLabels,
    pub actions: Vec<PhotosAction>,
}

/// The question, over everything (the grid hidden behind it).
fn question(s: &PhotosState) -> impl View<Color, PhotosState> + use<> {
    const W: u32 = 700;
    const H: u32 = 320;
    let button_w = (W - 80 - 24) / 2;
    let text_w = W - 80;
    let line = INTER_40.vertical_metrics().line_height();
    ZStack::new((
        // Swallows the touches outside the card.
        Button::new(
            |_: &mut PhotosState| {},
            |_| Rectangle.foreground_color(BACKGROUND.with_opacity(0.9)),
        ),
        ZStack::new((
            RoundedRectangle::new(28).foreground_color(CARD),
            label(s.question.clone(), &INTER_40, TEXT)
                .size(Some(text_w), Some(line))
                .align(Align::Start, Align::Start)
                .offset(40, 40),
            Text::new(s.labels.photos_removed.clone(), &INTER_30)
                .foreground_color(TEXT_DIM)
                .frame()
                .with_width(text_w)
                .with_alignment(Alignment::TopLeading)
                .offset(40, 104),
            button(
                s.labels.cancel.clone(),
                ButtonKind::Normal,
                true,
                None,
                false,
                button_w,
                |s: &mut PhotosState| s.actions.push(PhotosAction::Cancel),
            )
            .offset(40, H as i32 - 88 - 40),
            button(
                s.labels.delete.clone(),
                ButtonKind::Danger,
                true,
                None,
                false,
                button_w,
                |s: &mut PhotosState| s.actions.push(PhotosAction::Confirm),
            )
            .offset((W - button_w - 40) as i32, H as i32 - 88 - 40),
        ))
        .with_alignment(Alignment::TopLeading)
        .frame_sized(W, H)
        .with_alignment(Alignment::TopLeading)
        .offset((crate::scene::WIDTH - W) as i32 / 2, 200),
    ))
    .with_alignment(Alignment::TopLeading)
}

/// The page.
pub fn view(s: &PhotosState) -> impl View<Color, PhotosState> + use<> {
    let l = &s.labels;
    let title_w = crate::scene::WIDTH - 2 * 420;
    ZStack::new((
        Rectangle.foreground_color(BACKGROUND),
        back_button(l.settings.clone(), |s: &mut PhotosState| {
            s.actions.push(PhotosAction::Back);
        })
        .frame_sized(380, 88)
        .offset(24, 20),
        label(
            elide(&INTER_40, &s.title, title_w).into_owned(),
            &INTER_40,
            TEXT,
        )
        .centered_in(title_w, 88)
        .offset(420, 20),
        button(
            l.delete.clone(),
            ButtonKind::Danger,
            s.can_delete,
            Some(IconKind::Trash),
            false,
            260,
            |s: &mut PhotosState| s.actions.push(PhotosAction::Delete),
        )
        .offset(crate::scene::WIDTH as i32 - 260 - 24, 20),
        if_view!((s.confirming) { question(s) }),
    ))
    .with_alignment(Alignment::TopLeading)
}
