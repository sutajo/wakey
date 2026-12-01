//! The sound of the alarm being edited (`sound_page.slint`): source (files /
//! TIDAL), the list of sounds, volume, fade-in and a preview. Tapping a row
//! chooses it; the choice goes back to the alarm page with "‹ Alarm" and is
//! saved with it.
//!
//! ```text
//! ┌ ‹ Alarm ──────────────────────────────────────────────┐
//! │ (Files | TIDAL)           │ Volume                    │
//! │ ⤮ Random                  │ ───────●──────            │
//! │ Morning light          ✓  │ Fade in                   │
//! │ Birdsong                  │ (off)(10 s)(30 s)(60 s)   │
//! │ AirDrop ready for …       │ [▶ Preview]               │
//! └───────────────────────────────────────────────────────┘
//! ```
//!
//! The list scrolls on the firmware's list layer, from rows drawn by
//! [`sound_row_page`] (the page's rows, opaque); the page draws the still
//! list and takes its taps.

use crate::boxed::boxed;
use crate::color::Color;
use crate::controls::{SegmentDrag, segment};
use crate::font::{INTER_30, INTER_40};
use crate::icon::{IconKind, icon, icon_weighted};
use crate::label::{Align, label};
use crate::picture::{self, PictureId};
use crate::text::elide;
use crate::theme::{
    ACCENT, ACCENT_DARK, BACKGROUND, CARD, ERROR, SELECTED, SURFACE, TEXT, TEXT_DIM, TEXT_FAINT,
};
use crate::widgets::{ButtonKind, back_button, button, marquee, pills, slider};
use buoyant::if_view;
use buoyant::view::prelude::*;

/// Where the list is (its card), its rows' pitch and the card's corners
/// (the list layer's too).
pub const LIST_X: i32 = 40;
pub const LIST_Y: i32 = 244;
/// The settings card right of the list: as wide as the four fade-in pills
/// (4 × 104 + 3 × 12) plus its margins.
pub const SETTINGS_W: u32 = 4 * 104 + 3 * 12 + 2 * 32;
pub const LIST_W: u32 = crate::scene::WIDTH - 40 - 40 - 24 - SETTINGS_W;
pub const LIST_H: u32 = 444;
pub const PITCH: u32 = 112;
pub const CORNER_RADIUS: u16 = 28;
/// How far a finger moves before the touch counts as a scroll.
pub const SLOP: f32 = 12.0;
/// Rows that can show at once in the list.
const VISIBLE: usize = 5;

/// What a row is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SoundRowKind {
    /// "Random": another sound of the tab every day.
    Random,
    #[default]
    File,
    /// With a cover.
    TidalTrack,
    /// A note at the end of the list (AirDrop's state); not a choice.
    AirdropNote,
    /// A file arriving by AirDrop (with `progress`); not a choice.
    AirdropFile,
}

impl SoundRowKind {
    /// A row that can be picked (not one of AirDrop's).
    pub fn is_choice(self) -> bool {
        !matches!(self, Self::AirdropNote | Self::AirdropFile)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SoundTab {
    #[default]
    Files,
    Tidal,
}

/// What the TIDAL tab shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TidalView {
    /// The tracks, or a note on why there are none.
    #[default]
    List,
    /// A login code to confirm.
    Login,
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundRow {
    pub title: String,
    /// Second line (artist, "changes every day"), or empty.
    pub sub: String,
    pub selected: bool,
    pub kind: SoundRowKind,
    /// A TIDAL track's album cover (88 × 88); none while not on the card.
    pub cover: Option<PictureId>,
    /// A download under way: how far (0–1), drawn as a bar under the row;
    /// below 0: none.
    pub progress: f32,
    /// A TIDAL track whose download failed: greyed out, the failed mark at
    /// the end instead of the check, cannot be picked.
    pub failed: bool,
}

impl Default for SoundRow {
    fn default() -> Self {
        Self {
            title: String::new(),
            sub: String::new(),
            selected: false,
            kind: SoundRowKind::File,
            cover: None,
            progress: -1.0,
            failed: false,
        }
    }
}

/// Where a row's texts start: after the cover, or the random icon (on the
/// TIDAL tab in the covers' column).
fn text_x(kind: SoundRowKind, tab: SoundTab) -> i32 {
    match (kind, tab) {
        (SoundRowKind::TidalTrack, _) | (SoundRowKind::Random, SoundTab::Tidal) => 132,
        (SoundRowKind::Random, _) => 96,
        _ => 32,
    }
}

/// The second line of `row` on `tab` scrolls (too wide for its place).
pub fn sub_scrolls(row: &SoundRow, tab: SoundTab) -> bool {
    !row.sub.is_empty()
        && row.kind != SoundRowKind::AirdropNote
        && INTER_30.width(&row.sub) as i32 > LIST_W as i32 - text_x(row.kind, tab) - 96
}

/// One row, `LIST_W` × `PITCH`, as the page draws it (`opaque` false: the
/// card shows through) and as the list layer renders it (`opaque`).
fn sound_row<S>(
    row: &SoundRow,
    tab: SoundTab,
    marquee_ms: u32,
    opaque: bool,
    pressed: bool,
) -> impl View<Color, S> + use<S> {
    let background = if pressed && !row.failed && row.kind.is_choice() {
        Some(SURFACE)
    } else if row.selected {
        Some(SELECTED)
    } else if opaque {
        Some(CARD)
    } else {
        None
    };
    let note = row.kind == SoundRowKind::AirdropNote;
    let x = text_x(row.kind, tab);
    let text_w = (LIST_W as i32 - x - 96).max(0) as u32;
    let has_sub = !row.sub.is_empty();
    let title = (!note).then(|| {
        let color = if row.failed { TEXT_FAINT } else { TEXT };
        label(
            elide(&INTER_40, &row.title, text_w).into_owned(),
            &INTER_40,
            color,
        )
        .size(Some(text_w), Some(if has_sub { 54 } else { PITCH }))
        .align(Align::Start, Align::Center)
        .offset(x, if has_sub { 10 } else { 0 })
    });
    // Scrolls if too long (artist, "No longer in the playlist").
    let sub = (has_sub && !note).then(|| {
        let color = if row.failed { TEXT_FAINT } else { TEXT_DIM };
        marquee(row.sub.clone(), &INTER_30, color, text_w, 40, marquee_ms)
            .frame_sized(text_w, 40)
            .clipped()
            .offset(x, 62)
    });
    // The AirDrop note: centred, faint, as the list's other notes.
    let note_text = note.then(|| {
        Text::new(row.title.clone(), &INTER_30)
            .multiline_text_alignment(HorizontalTextAlignment::Center)
            .foreground_color(TEXT_FAINT)
            .frame_sized(LIST_W - 80, PITCH)
            .offset(40, 0)
    });
    let bar = (row.progress >= 0.0).then(|| {
        Rectangle.foreground_color(ACCENT_DARK).frame_sized(
            (LIST_W as f32 * row.progress.clamp(0.0, 1.0)).round() as u32,
            PITCH,
        )
    });
    let shuffle = (row.kind == SoundRowKind::Random).then(|| {
        icon(IconKind::Shuffle, 44)
            .foreground_color(ACCENT)
            .offset(if tab == SoundTab::Tidal { 46 } else { 32 }, 34)
    });
    let cover = (row.kind == SoundRowKind::TidalTrack).then(|| {
        ZStack::new((
            Rectangle.foreground_color(SURFACE),
            row.cover.map(picture::view),
        ))
        .with_alignment(Alignment::TopLeading)
        .frame_sized(88, 88)
        .opacity(if row.failed { 102 } else { 255 })
        .offset(24, 12)
    });
    let check = (row.selected && !row.failed).then(|| {
        icon_weighted(IconKind::Check, 64, 45)
            .foreground_color(ACCENT)
            .offset(LIST_W as i32 - 90, 24)
    });
    // Failed: a white cross on a red circle.
    let failed = row.failed.then(|| {
        ZStack::new((
            Circle.foreground_color(ERROR),
            icon(IconKind::Cross, 30).foreground_color(TEXT),
        ))
        .frame_sized(44, 44)
        .offset(LIST_W as i32 - 80, 34)
    });
    ZStack::new((
        background.map(|c| Rectangle.foreground_color(c)),
        note_text,
        bar,
        shuffle,
        cover,
        title,
        sub,
        check,
        failed,
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(LIST_W, PITCH)
    .with_alignment(Alignment::TopLeading)
}

/// One row as the list layer renders it into its ring (opaque, on the
/// card's colour).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SoundRowPage {
    pub row: SoundRow,
    pub tab: SoundTab,
    /// The scrolling second line's clock, where the page has it.
    pub marquee_ms: u32,
}

/// [`SoundRowPage`]'s view, `LIST_W` × `PITCH`.
pub fn sound_row_page(s: &SoundRowPage) -> impl View<Color, SoundRowPage> + use<> {
    sound_row(&s.row, s.tab, s.marquee_ms, true, false)
}

/// What was touched, for the app.
#[derive(Clone, Debug, PartialEq)]
pub enum SoundAction {
    Back,
    /// Saves the whole alarm and shows the list (as on the alarm page).
    Save,
    SelectTab(SoundTab),
    /// The row (of the tab shown) was picked.
    Select(usize),
    Volume(u8),
    /// Index into 0, 10, 30, 60 s.
    Fade(usize),
    /// The preview started or stopped.
    Preview,
}

/// The page's words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoundLabels {
    pub alarm: String,
    pub save: String,
    pub files: String,
    pub volume: String,
    pub fade_in: String,
    pub off: String,
    pub preview: String,
    pub stop: String,
    pub tidal_scan: String,
}

/// What the page shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SoundState {
    /// The tab bar's choice.
    pub tab: SoundTab,
    /// The list shown: follows `tab` once the tab bar's highlight has
    /// arrived (the list's repaint does not stall the slide).
    pub shown_tab: SoundTab,
    pub rows: Vec<SoundRow>,
    pub tidal_rows: Vec<SoundRow>,
    /// A note below the TIDAL tab's rows (why there are none), or empty.
    pub tidal_empty: String,
    /// Scroll positions of both lists, whole pixels (the list layer's).
    pub files_scroll: i32,
    pub tidal_scroll: i32,
    /// The list layer moves the list.
    pub layer_active: bool,
    /// The scrolling texts' clock (ms), advanced by the app while the page
    /// draws the list.
    pub marquee_ms: u32,
    pub volume: u8,
    /// Index into 0, 10, 30, 60 s.
    pub fade: usize,
    pub previewing: bool,
    pub tidal_view: TidalView,
    /// The login link's QR code, 300 × 300.
    pub tidal_qr: Option<PictureId>,
    /// The login code as a line ("Code: ABCDE").
    pub tidal_code: String,
    /// Saving possible: a change, at least one day.
    pub can_save: bool,
    /// Caps over the list card's corners ([`picture::corner_caps`]).
    pub caps: Option<[PictureId; 4]>,
    /// The tab bar's drag (the page's).
    pub drag: SegmentDrag,
    pub labels: SoundLabels,
    pub actions: Vec<SoundAction>,
}

impl SoundState {
    /// The rows of the tab shown, and its scroll position.
    pub fn shown(&self) -> (&[SoundRow], i32) {
        match self.shown_tab {
            SoundTab::Files => (&self.rows, self.files_scroll),
            SoundTab::Tidal => (&self.tidal_rows, self.tidal_scroll),
        }
    }
}

/// The still list of the tab shown: the rows in view, the note below them.
fn list(s: &SoundState) -> impl View<Color, SoundState> + use<> {
    let (rows, scroll) = s.shown();
    let tab = s.shown_tab;
    let first = (scroll.max(0) / PITCH as i32) as usize;
    let shown: Vec<(usize, i32, SoundRow)> = (first..first + VISIBLE)
        .filter_map(|i| {
            rows.get(i)
                .map(|r| (i, i as i32 * PITCH as i32 - scroll, r.clone()))
        })
        .collect();
    let ms = s.marquee_ms;
    let slot = move |k: usize| {
        shown.get(k).cloned().map(|(i, y, row)| {
            let choice = row.kind.is_choice();
            boxed(
                Button::new(
                    move |s: &mut SoundState| {
                        if choice {
                            s.actions.push(SoundAction::Select(i));
                        }
                    },
                    move |state| sound_row(&row, tab, ms, false, state.is_pressed()),
                )
                .offset(0, y),
            )
        })
    };
    let empty = (tab == SoundTab::Tidal && !s.tidal_empty.is_empty()).then(|| {
        let y = rows.len() as i32 * PITCH as i32 - scroll;
        Text::new(s.tidal_empty.clone(), &INTER_30)
            .multiline_text_alignment(HorizontalTextAlignment::Center)
            .foreground_color(TEXT_FAINT)
            .frame_sized(LIST_W - 80, (LIST_H as i32 - y).max(0) as u32)
            .offset(40, y)
    });
    ZStack::new((empty, slot(0), slot(1), slot(2), slot(3), slot(4)))
        .with_alignment(Alignment::TopLeading)
}

/// The TIDAL login: the QR code of the link, and the code.
fn login(s: &SoundState) -> impl View<Color, SoundState> + use<> {
    let text_x = 384;
    let text_w = LIST_W - text_x as u32 - 32;
    ZStack::new((
        ZStack::new((
            RoundedRectangle::new(16).foreground_color(Color::WHITE),
            s.tidal_qr.map(|id| picture::view(id).offset(10, 10)),
        ))
        .with_alignment(Alignment::TopLeading)
        .frame_sized(320, 320)
        .with_alignment(Alignment::TopLeading)
        .offset(32, (LIST_H as i32 - 320) / 2),
        Text::new(s.labels.tidal_scan.clone(), &INTER_30)
            .foreground_color(TEXT)
            .frame()
            .with_width(text_w)
            .with_alignment(Alignment::TopLeading)
            .offset(text_x, 64),
        label(s.tidal_code.clone(), &INTER_40, TEXT_DIM)
            .size(Some(text_w), None)
            .align(Align::Start, Align::Start)
            .offset(text_x, 260),
    ))
    .with_alignment(Alignment::TopLeading)
}

/// The list's card: the list or the login, its corners capped.
fn card(s: &SoundState) -> impl View<Color, SoundState> + use<> {
    let login_shown = s.shown_tab == SoundTab::Tidal && s.tidal_view == TidalView::Login;
    let caps = s
        .caps
        .map(|caps| picture::caps_view(caps, CORNER_RADIUS, LIST_W, LIST_H));
    ZStack::new((
        RoundedRectangle::new(CORNER_RADIUS).foreground_color(CARD),
        if_view!((login_shown) { login(s) } else { list(s) }),
        // Over everything in the card: its rounded corners.
        caps,
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(LIST_W, LIST_H)
    .with_alignment(Alignment::TopLeading)
    .clipped()
    .offset(LIST_X, LIST_Y)
}

/// Volume, fade-in and the preview.
fn settings(s: &SoundState) -> impl View<Color, SoundState> + use<> {
    let l = &s.labels;
    let heading = |text: String, y: i32| {
        label(text, &INTER_40, TEXT)
            .size(None, Some(48))
            .align(Align::Start, Align::Center)
            .offset(32, y)
    };
    let fades = vec![l.off.clone(), "10 s".into(), "30 s".into(), "60 s".into()];
    let (icon_kind, text) = if s.previewing {
        (IconKind::Stop, l.stop.clone())
    } else {
        (IconKind::Play, l.preview.clone())
    };
    ZStack::new((
        RoundedRectangle::new(28).foreground_color(CARD),
        heading(l.volume.clone(), 24),
        // Never silent (`wakey_core::alarm::VOLUME_MIN`).
        slider(s.volume, 1, SETTINGS_W - 64, |s: &mut SoundState, v| {
            s.volume = v;
            s.actions.push(SoundAction::Volume(v));
        })
        .offset(32, 92),
        heading(l.fade_in.clone(), 216),
        pills(fades, s.fade, |s: &mut SoundState, i| {
            s.fade = i;
            s.actions.push(SoundAction::Fade(i));
        })
        .offset(32, 280),
        button(
            text,
            ButtonKind::Normal,
            true,
            Some(icon_kind),
            false,
            320,
            |s: &mut SoundState| s.actions.push(SoundAction::Preview),
        )
        .offset(32, 420),
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(SETTINGS_W, 556)
    .with_alignment(Alignment::TopLeading)
    .offset((crate::scene::WIDTH - 24 - SETTINGS_W) as i32, 132)
}

/// The page.
pub fn view(s: &SoundState) -> impl View<Color, SoundState> + use<> {
    let l = &s.labels;
    let selected = usize::from(s.tab == SoundTab::Tidal);
    ZStack::new((
        Rectangle.foreground_color(BACKGROUND),
        back_button(l.alarm.clone(), |s: &mut SoundState| {
            s.actions.push(SoundAction::Back);
        })
        .frame_sized(240, 88)
        .offset(24, 20),
        button(
            l.save.clone(),
            ButtonKind::Primary,
            s.can_save,
            None,
            true,
            240,
            |s: &mut SoundState| s.actions.push(SoundAction::Save),
        )
        .offset(crate::scene::WIDTH as i32 - 264, 20),
        segment(
            vec![l.files.clone(), "TIDAL".into()],
            selected,
            LIST_W,
            s.drag,
            move |s: &mut SoundState, g| {
                let current = usize::from(s.tab == SoundTab::Tidal);
                if let Some(i) = s.drag.gesture(g, 2, LIST_W, current) {
                    let tab = if i == 0 {
                        SoundTab::Files
                    } else {
                        SoundTab::Tidal
                    };
                    s.tab = tab;
                    s.actions.push(SoundAction::SelectTab(tab));
                }
            },
        )
        .offset(LIST_X, 132),
        card(s),
        settings(s),
    ))
    .with_alignment(Alignment::TopLeading)
}
