//! The settings (`settings_page.slint`): tabs on the left, the chosen tab's
//! settings on the right, one row each (a name and its value). The Photos
//! tab has controls instead: photos as the clock face's background (on or
//! off, how often they change), the first photos, how many there are, and
//! a note (AirDrop, a file it refused).
//!
//! ```text
//! ┌ ‹ Clock ──────────────────────────────────────────────┐
//! │ (Display)   │ Screen off                 In the dark  │
//! │  Wi-Fi      │ After                             60 s  │
//! │  Photos     │                                         │
//! │  About      │ Brightness at night               35 %  │
//! └───────────────────────────────────────────────────────┘
//! ```
//!
//! What the rows say is the app's; the page only draws them.

use crate::color::Color;
use crate::controls::tab_bar;
use crate::custom::corners;
use crate::font::{INTER_30, INTER_40};
use crate::icon::{IconKind, icon};
use crate::label::{Align, label};
use crate::picture::{self, PictureId};
use crate::text::elide;
use crate::theme::{ACCENT, ACCENT_DARK, BACKGROUND, CARD, SURFACE, TEXT, TEXT_DIM};
use crate::widgets::{back_button, pills, switch};
use buoyant::if_view;
use buoyant::view::prelude::*;

/// The tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    Display,
    Wifi,
    Photos,
    About,
}

impl SettingsTab {
    pub const ALL: [Self; 4] = [Self::Display, Self::Wifi, Self::Photos, Self::About];

    fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// A setting: its name and its value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingRow {
    pub label: String,
    pub value: String,
}

/// One of the Photos tab's first photos: its thumbnail (182 × 104), or how
/// far its conversion is (`preparing`, `progress` 0–1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StripItem {
    pub picture: Option<PictureId>,
    pub preparing: bool,
    pub progress: f32,
}

/// The page's fixed words, in the language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsLabels {
    pub clock: String,
    /// The tabs' names, in [`SettingsTab::ALL`]'s order.
    pub tabs: [String; 4],
    pub photos_on: String,
    pub photos_change: String,
    pub show_all: String,
    pub tile_now: String,
}

/// What the page shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsState {
    pub tab: SettingsTab,
    /// The chosen tab's rows (none on the Photos tab).
    pub rows: Vec<SettingRow>,
    /// The Photos tab: photos instead of the sky, the minutes per photo
    /// chosen (index into `change_items`), the first photos (up to four),
    /// how many more there are, which of them is on the clock now, "12
    /// photos", and a note.
    pub photos_on: bool,
    pub photos_change: usize,
    pub change_items: Vec<String>,
    pub strip: Vec<StripItem>,
    pub more: u32,
    pub now: Option<usize>,
    pub count: String,
    pub note: String,
    pub labels: SettingsLabels,
    pub actions: Vec<SettingsAction>,
}

/// What the page did, for the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    Back,
    SelectTab(SettingsTab),
    PhotosToggled(bool),
    PhotosChange(usize),
    /// The strip or the count was touched: the photo grid.
    ShowAll,
}

/// The card: from below the header to the margin at the bottom.
const CARD_X: i32 = 40 + 320 + 24;
const CARD_Y: i32 = 132;
const CARD_W: u32 = crate::scene::WIDTH - CARD_X as u32 - 40;
const CARD_H: u32 = crate::scene::HEIGHT - CARD_Y as u32 - 32;
/// Rows: their height, the first's top in the card.
const PITCH: i32 = 104;
const TOP: i32 = 18;

/// A line between rows, at `y` in the card.
fn divider(y: i32) -> impl View<Color, SettingsState> + use<> {
    Rectangle
        .foreground_color(SURFACE)
        .frame_sized(CARD_W - 80, 2)
        .offset(40, y)
}

/// A row, `CARD_W` × 104: the name left, the value right, a line above
/// all but the first; a value too long for 40 px (a time zone rule) takes
/// 30 px before it is cut.
fn row(r: &SettingRow, i: usize) -> impl View<Color, SettingsState> + use<> {
    let label_w = INTER_40.width(&r.label) as i32;
    let value_x = 40 + label_w + 40;
    let value_w = (CARD_W as i32 - value_x - 40).max(0) as u32;
    let font = crate::text::fitting(&[&INTER_40, &INTER_30], &r.value, value_w);
    let value = elide(font, &r.value, value_w).into_owned();
    ZStack::new((
        if_view!((i > 0) { divider(0) }),
        label(r.label.clone(), &INTER_40, TEXT)
            .size(None, Some(PITCH as u32))
            .align(Align::Start, Align::Center)
            .offset(40, 0),
        label(value, font, TEXT_DIM)
            .size(Some(value_w), Some(PITCH as u32))
            .align(Align::End, Align::Center)
            .offset(value_x, 0),
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(CARD_W, PITCH as u32)
    .with_alignment(Alignment::TopLeading)
}

static INDICES: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

/// The rows of the tab shown (eight at most fit).
fn rows(s: &SettingsState) -> impl View<Color, SettingsState> + use<> {
    let rows = s.rows.clone();
    let n = rows.len().min(INDICES.len());
    ForEach::<8>::new_vertical(&INDICES[..n], move |&i: &usize| row(&rows[i], i))
        .with_alignment(HorizontalAlignment::Leading)
        .offset(0, TOP)
}

/// A photo being prepared: the conversion's progress filling the box from
/// the left (`PreparingPhoto` with no rounding), a picture placeholder.
fn preparing(progress: f32, w: u32, h: u32) -> impl View<Color, SettingsState> + use<> {
    let fill = (w as f32 * progress.clamp(0.0, 1.0)).round() as u32;
    ZStack::new((
        corners(0, 0, 0, 0)
            .foreground_color(ACCENT_DARK)
            .frame_sized(fill, h),
        icon(IconKind::Photo, 44)
            .foreground_color(TEXT_DIM)
            .frame_sized(w, h),
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(w, h)
    .with_alignment(Alignment::TopLeading)
}

/// The strip's thumbnails, 182 × 104 each.
const THUMB_W: u32 = (CARD_W - 2 * 40 - 3 * 16) / 4;
const THUMB_H: u32 = 104;

fn strip_item(
    item: &StripItem,
    i: usize,
    more: u32,
    now: Option<usize>,
    now_text: &str,
) -> impl View<Color, SettingsState> + use<> {
    let content = if item.preparing { None } else { item.picture };
    let preparing_view = item
        .preparing
        .then(|| preparing(item.progress, THUMB_W, THUMB_H));
    let plus = (i == 3 && more > 0).then(|| {
        ZStack::new((
            Rectangle.foreground_color(BACKGROUND.with_alpha(158)),
            label(format!("+{more}"), &INTER_40, TEXT).centered_in(THUMB_W, THUMB_H),
        ))
        .frame_sized(THUMB_W, THUMB_H)
    });
    let badge = (now == Some(i)).then(|| {
        let w = INTER_30.width(now_text) + 24;
        ZStack::new((
            RoundedRectangle::new(20).foreground_color(ACCENT),
            label(now_text.to_owned(), &INTER_30, BACKGROUND).centered_in(w, 40),
        ))
        .frame_sized(w, 40)
        .offset(8, THUMB_H as i32 - 40 - 8)
    });
    ZStack::new((
        Rectangle
            .foreground_color(SURFACE)
            .frame_sized(THUMB_W, THUMB_H),
        content.map(picture::view),
        preparing_view,
        plus,
        badge,
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(THUMB_W, THUMB_H)
    .with_alignment(Alignment::TopLeading)
}

/// The Photos tab's controls, rows as the other tabs' (104 px each).
fn photos_tab(s: &SettingsState) -> impl View<Color, SettingsState> + use<> {
    let strip_y = TOP + 2 * PITCH + 24;
    let pills_w = 4 * 104 + 3 * 12;
    let items: Vec<_> = s
        .strip
        .iter()
        .take(4)
        .enumerate()
        .map(|(i, item)| strip_item(item, i, s.more, s.now, &s.labels.tile_now))
        .collect();
    let has_strip = !items.is_empty();
    let show_all_w = INTER_40.width(&s.labels.show_all) + 8 + 36;
    let mut items = items.into_iter();
    let mut next = || items.next();
    let strip = HStack::new((next(), next(), next(), next()))
        .with_spacing(16)
        .offset(40, strip_y);
    let note = Text::new(s.note.clone(), &INTER_30)
        .multiline_text_alignment(HorizontalTextAlignment::Center)
        .foreground_color(TEXT_DIM)
        .frame_sized(
            CARD_W - 80,
            (CARD_H as i32 - (strip_y + 104 + PITCH) - 24) as u32,
        )
        .offset(40, strip_y + 104 + PITCH);
    let row_label = |text: String, y: i32| {
        label(text, &INTER_40, TEXT)
            .size(None, Some(PITCH as u32))
            .align(Align::Start, Align::Center)
            .offset(40, y)
    };
    let controls = ZStack::new((
        divider(TOP + PITCH),
        divider(TOP + 2 * PITCH),
        row_label(s.labels.photos_on.clone(), TOP),
        switch(s.photos_on, true, true, |s: &mut SettingsState| {
            let on = !s.photos_on;
            s.actions.push(SettingsAction::PhotosToggled(on));
        })
        .offset(CARD_W as i32 - 128 - 40, TOP + (PITCH - 72) / 2),
        row_label(s.labels.photos_change.clone(), TOP + PITCH),
        pills(
            s.change_items.clone(),
            s.photos_change,
            |s: &mut SettingsState, i| {
                s.actions.push(SettingsAction::PhotosChange(i));
            },
        )
        .offset(CARD_W as i32 - pills_w - 40, TOP + PITCH + (PITCH - 88) / 2),
    ))
    .with_alignment(Alignment::TopLeading);
    ZStack::new((
        controls,
        // The first photos and their number: touched, the grid of all of
        // them (acts on touch: it changes the page).
        if_view!((has_strip) {
            Button::new(
                |s: &mut SettingsState| s.actions.push(SettingsAction::ShowAll),
                |_| Rectangle.foreground_color(Color::TRANSPARENT).frame_sized(CARD_W, 104 + PITCH as u32 + 12),
            )
            .acting_on_press()
            .offset(0, strip_y - 12)
        }),
        strip,
        row_label(s.count.clone(), strip_y + 104),
        if_view!((has_strip) {
            HStack::new((
                label(s.labels.show_all.clone(), &INTER_40, TEXT_DIM)
                    .size(None, Some(PITCH as u32))
                    .align(Align::Start, Align::Center),
                icon(IconKind::Forward, 36).foreground_color(TEXT_DIM),
            ))
            .with_spacing(8)
            .offset(CARD_W as i32 - show_all_w as i32 - 40, strip_y + 104)
        }),
        note,
    ))
    .with_alignment(Alignment::TopLeading)
}

/// The page.
pub fn view(s: &SettingsState) -> impl View<Color, SettingsState> + use<> {
    let tabs: Vec<String> = s.labels.tabs.to_vec();
    let on_photos = s.tab == SettingsTab::Photos;
    ZStack::new((
        Rectangle.foreground_color(BACKGROUND),
        back_button(s.labels.clock.clone(), |s: &mut SettingsState| {
            s.actions.push(SettingsAction::Back);
        })
        .frame_sized(240, 88)
        .offset(24, 20),
        tab_bar(tabs, s.tab.index(), 320, |s: &mut SettingsState, i| {
            s.actions
                .push(SettingsAction::SelectTab(SettingsTab::ALL[i]));
        })
        .offset(40, 132),
        ZStack::new((
            RoundedRectangle::new(28).foreground_color(CARD),
            if_view!((on_photos) { photos_tab(s) } else { rows(s) }),
        ))
        .with_alignment(Alignment::TopLeading)
        .frame_sized(CARD_W, CARD_H)
        .with_alignment(Alignment::TopLeading)
        .offset(CARD_X, CARD_Y),
    ))
    .with_alignment(Alignment::TopLeading)
}
