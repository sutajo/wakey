//! The alarms (`alarm_list.slint`), one row each, sorted by time; the one
//! that rings next has its time in amber. Tap a row to edit it, its switch
//! to turn it on or off, swipe it left past two thirds of the width to
//! delete it (less springs back). "+ New" adds one.
//!
//! ```text
//! ┌ ‹ Clock ────────────────────────────────────── + New ┐
//! │ 06:30  Work                                    (  ●) │
//! │        Mo Tu We Th Fr Sa Su                          │
//! │ 07:15  Mo Tu We Th Fr Sa Su                    (  ●) │
//! └──────────────────────────────────────────────────────┘
//! ```
//!
//! Motion is the firmware's list layer: it sees every touch first and takes
//! one over once it moves more than [`SLOP`] (this page then gets a
//! cancel), scrolls or swipes pre-rendered pictures of the rows
//! ([`row_page`], the same rows), and when the motion ends hands the list
//! back at its new scroll position. This page draws the still list and
//! handles what is left on it: taps (open, switch) and the highlight of a
//! held row, drawn as one more row over it (only it repaints).

use crate::boxed::boxed;
use crate::color::Color;
use crate::font::{INTER_30, INTER_40, INTER_64};
use crate::icon::IconKind;
use crate::label::{Align, label};
use crate::pointer::{Gesture, Pointer};
use crate::text::elide;
use crate::theme::{ACCENT, BACKGROUND, CARD, DANGER, ERROR, SURFACE, TEXT, TEXT_DIM, TEXT_FAINT};
use crate::widgets::{ButtonKind, back_button, button, switch};
use buoyant::if_view;
use buoyant::primitives::Point;
use buoyant::view::prelude::*;
use core::time::Duration;

/// Where the list is, and its rows' shape (the list layer's too).
pub const X: i32 = 40;
pub const Y: i32 = 132;
pub const WIDTH: u32 = 1200;
pub const HEIGHT: u32 = 588;
/// A row's height, the space below it, and both together.
pub const ROW_HEIGHT: u32 = 150;
pub const GAP: u32 = 12;
pub const PITCH: u32 = ROW_HEIGHT + GAP;
pub const ROW_RADIUS: u16 = 28;
/// How far a finger moves before the touch counts as a scroll or a swipe.
pub const SLOP: f32 = 12.0;
/// A tap this close to a row's right edge toggles its switch.
const SWITCH_AREA: i32 = 220;
/// Rows that can show at once in the view.
const VISIBLE: usize = 5;

/// One alarm as its row shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct AlarmRow {
    pub id: u32,
    /// "06:30"
    pub time: String,
    /// Empty: the days take its place.
    pub name: String,
    /// Weekdays as bits: Monday = 1 … Sunday = 64.
    pub days: u8,
    pub enabled: bool,
    /// Rings next (amber time).
    pub next: bool,
}

/// A row's words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowLabels {
    pub delete: String,
    /// Monday to Sunday, short.
    pub weekdays: [String; 7],
}

/// The page's words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListLabels {
    pub clock: String,
    pub new_alarm: String,
    pub no_alarms: String,
    pub row: RowLabels,
}

/// What a row shows besides its alarm.
#[derive(Clone, Copy, Debug)]
struct Look {
    /// The content's offset (≤ 0: swiped left).
    dx: i32,
    /// The delete button's red behind the content even at `dx` 0.
    underlay: bool,
    /// Touched or being swiped.
    highlighted: bool,
    /// Changes animate (not in the list layer's pictures).
    animated: bool,
    /// The switch slides (not on the active row, which shows one alarm
    /// after the other).
    switch_animated: bool,
}

/// One alarm, `WIDTH` × `ROW_HEIGHT`: the card, "Delete" on the red behind
/// it when swiped, and the content: time, name, weekdays, switch.
fn row<S>(a: &AlarmRow, look: Look, labels: &RowLabels) -> impl View<Color, S> + use<S> {
    let ms = |ms: u64| Duration::from_millis(if look.animated { ms } else { 0 });
    let time_color = if !a.enabled {
        TEXT_FAINT
    } else if a.next {
        ACCENT
    } else {
        TEXT
    };
    let name_color = if a.enabled { TEXT } else { TEXT_FAINT };
    let named = !a.name.is_empty();
    let name_w = WIDTH - 290 - 200;
    let name = named.then(|| {
        label(
            elide(&INTER_40, &a.name, name_w).into_owned(),
            &INTER_40,
            name_color,
        )
        .size(Some(name_w), Some(52))
        .align(Align::Start, Align::Center)
        .animated(Animation::linear(ms(250)), name_color)
        .offset(290, 22)
    });
    let days_y = if named { 82 } else { 53 };
    let day = |i: usize| {
        let on = a.days >> i & 1 == 1;
        let color = if on && a.enabled {
            TEXT
        } else if on {
            TEXT_DIM
        } else {
            TEXT_FAINT
        };
        label(labels.weekdays[i].clone(), &INTER_30, color)
            .size(None, Some(44))
            .align(Align::Start, Align::Center)
            .animated(Animation::linear(ms(250)), color)
            .offset(290 + i as i32 * 64, days_y)
    };
    let days = ZStack::new((day(0), day(1), day(2), day(3), day(4), day(5), day(6)))
        .with_alignment(Alignment::TopLeading);
    let content_bg = if look.highlighted { SURFACE } else { CARD };
    let content = ZStack::new((
        // Lights up at once, fades out.
        RoundedRectangle::new(ROW_RADIUS)
            .foreground_color(content_bg)
            .animated(
                Animation::linear(if look.highlighted {
                    Duration::ZERO
                } else {
                    ms(120)
                }),
                look.highlighted,
            ),
        label(a.time.clone(), &INTER_64, time_color)
            .size(Some(220), Some(ROW_HEIGHT))
            .align(Align::Start, Align::Center)
            .animated(Animation::linear(ms(250)), time_color)
            .offset(40, 0),
        name,
        days,
        switch(
            a.enabled,
            look.animated && look.switch_animated,
            false,
            |_: &mut S| {},
        )
        .offset(WIDTH as i32 - 128 - 40, (ROW_HEIGHT as i32 - 72) / 2),
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(WIDTH, ROW_HEIGHT)
    .with_alignment(Alignment::TopLeading)
    .offset(look.dx, 0);
    let card = if look.dx < 0 || look.underlay {
        DANGER
    } else {
        CARD
    };
    ZStack::new((
        RoundedRectangle::new(ROW_RADIUS).foreground_color(card),
        label(labels.delete.clone(), &INTER_40, TEXT)
            .centered_in(220, ROW_HEIGHT)
            .offset(WIDTH as i32 - 220, 0),
        content,
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(WIDTH, ROW_HEIGHT)
    .with_alignment(Alignment::TopLeading)
}

/// One row as the list layer renders it into its ring: on the list's
/// background, with the gap below; not animated (it shows one alarm after
/// the other, rendered right after each change).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowPage {
    pub alarm: AlarmRow,
    /// For the pictures of a swipe: the content's offset, its highlight,
    /// and the row on the delete button's red (which shows around the
    /// content's right corners once it is swiped).
    pub dx: i32,
    pub highlighted: bool,
    pub underlay: bool,
    pub labels: RowLabels,
}

/// [`RowPage`]'s view, `WIDTH` × `PITCH`.
pub fn row_page(s: &RowPage) -> impl View<Color, RowPage> + use<> {
    let look = Look {
        dx: s.dx,
        underlay: s.underlay,
        highlighted: s.highlighted,
        animated: false,
        switch_animated: true,
    };
    ZStack::new((
        Rectangle.foreground_color(BACKGROUND),
        if_view!((s.underlay) {
            Rectangle
                .foreground_color(DANGER)
                .frame_sized(WIDTH, ROW_HEIGHT)
        }),
        row(&s.alarm, look, &s.labels),
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(WIDTH, PITCH)
    .with_alignment(Alignment::TopLeading)
}

/// What was touched, for the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListAction {
    Back,
    Add,
    Open(u32),
    Toggle(u32, bool),
    /// A finger came down on the list: call [`AlarmListState::hold_elapsed`]
    /// 40 ms later (the row lights up only if it is still held there).
    Hold,
    /// A highlight fades out: call [`AlarmListState::settle_elapsed`]
    /// 150 ms later (longer than the fade).
    Settle,
}

/// The finger on the still list (scrolls and swipes are the layer's).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListTouch {
    pressed: bool,
    /// The touch moved without the layer taking it (a list that fits the
    /// view, no row under the finger): nothing happens on release.
    ignore: bool,
    /// Where it came down, in the view.
    at: Point,
    /// The row under the finger.
    touched: Option<usize>,
    /// The finger rested on the row for 40 ms: only then it lights up, so a
    /// touch that turns into a scroll or swipe at once changes nothing.
    held: bool,
    /// The row drawn as active (lit, or its highlight fading).
    active: Option<usize>,
    /// The active row's highlight is still fading after the finger left.
    settling: bool,
}

impl ListTouch {
    /// The held row shows its highlight.
    fn pressing(&self) -> bool {
        self.pressed && self.touched == self.active && !self.ignore && self.held
    }

    /// No feedback left to show: the active row goes away.
    fn release_active(&mut self) {
        if !self.pressing() {
            self.active = None;
        }
    }
}

/// What the page shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AlarmListState {
    pub rows: Vec<AlarmRow>,
    /// How far the still list is scrolled (0 = top), whole pixels.
    pub scroll: i32,
    /// The list layer shows the list (scrolling, or a row swiped): no touch
    /// feedback here.
    pub layer_active: bool,
    /// A switch or delete that could not be saved, or empty.
    pub error: String,
    pub labels: ListLabels,
    /// The page's own.
    pub touch: ListTouch,
    /// What was touched since the app last looked.
    pub actions: Vec<ListAction>,
}

impl AlarmListState {
    /// The layer takes the list (`true`) or gives it back.
    pub fn set_layer_active(&mut self, on: bool) {
        self.layer_active = on;
        if on {
            self.touch.active = None;
        }
    }

    /// 40 ms after a finger came down ([`ListAction::Hold`]).
    pub fn hold_elapsed(&mut self) {
        let t = &mut self.touch;
        if t.pressed && !t.ignore && t.touched.is_some() && t.at.x <= WIDTH as i32 - SWITCH_AREA {
            t.held = true;
            t.active = t.touched;
        }
    }

    /// 150 ms after a highlight began to fade ([`ListAction::Settle`]).
    pub fn settle_elapsed(&mut self) {
        self.touch.settling = false;
        self.touch.release_active();
    }

    /// The row at `y` in the view, if the finger is on one (not a gap).
    fn row_at(&self, y: i32) -> Option<usize> {
        let content = y + self.scroll;
        let i = content.div_euclid(PITCH as i32);
        (i >= 0
            && (i as usize) < self.rows.len()
            && content - i * PITCH as i32 <= ROW_HEIGHT as i32)
            .then_some(i as usize)
    }

    /// A highlight shown: let it fade (the active row stays drawn until
    /// then); else the active row goes.
    fn let_go(&mut self, animates: bool) {
        self.touch.ignore = false;
        self.touch.held = false;
        self.touch.pressed = false;
        if animates {
            self.touch.settling = true;
            self.actions.push(ListAction::Settle);
        } else {
            self.touch.release_active();
        }
    }

    fn gesture(&mut self, g: Gesture) {
        match g {
            Gesture::Down(p) => {
                self.touch.pressed = true;
                self.touch.ignore = false;
                self.touch.held = false;
                self.touch.at = p;
                self.touch.touched = self.row_at(p.y);
                self.actions.push(ListAction::Hold);
            }
            Gesture::Move(p) => {
                let t = &mut self.touch;
                if !t.ignore
                    && ((p.x - t.at.x).abs() as f32 > SLOP || (p.y - t.at.y).abs() as f32 > SLOP)
                {
                    t.ignore = true;
                }
            }
            Gesture::Up(p) => {
                let t = &self.touch;
                let tapped = (!t.ignore).then_some(t.touched).flatten();
                let toggles = tapped.is_some() && p.x > WIDTH as i32 - SWITCH_AREA;
                // Feedback was shown: let it fade. Not after a toggle: the
                // switch slides in the row below.
                let animates = !toggles && t.pressing();
                if let Some(a) = tapped.and_then(|i| self.rows.get(i)) {
                    self.actions.push(if toggles {
                        ListAction::Toggle(a.id, !a.enabled)
                    } else {
                        ListAction::Open(a.id)
                    });
                }
                self.let_go(animates);
            }
            Gesture::Cancel => {
                let animates = self.touch.pressing();
                self.let_go(animates);
            }
        }
    }
}

/// The still list: the rows in view, and the active one over its row.
fn list(s: &AlarmListState) -> impl View<Color, AlarmListState> + use<> {
    let first = (s.scroll.max(0) / PITCH as i32) as usize;
    let look = Look {
        dx: 0,
        underlay: false,
        highlighted: false,
        animated: true,
        switch_animated: true,
    };
    let at = |i: usize| i as i32 * PITCH as i32 - s.scroll;
    let shown: Vec<(i32, AlarmRow)> = (first..first + VISIBLE)
        .filter_map(|i| s.rows.get(i).map(|a| (at(i), a.clone())))
        .collect();
    let t = &s.touch;
    let active = t
        .active
        .filter(|&i| i < s.rows.len() && !s.layer_active && (t.pressing() || t.settling))
        .map(|i| (at(i), s.rows[i].clone(), t.pressing()));
    let labels = s.labels.row.clone();
    Pointer::new(
        |s: &mut AlarmListState, g, _| s.gesture(g),
        move |_| {
            let slot = |k: usize| {
                shown
                    .get(k)
                    .map(|(y, a)| boxed(row(a, look, &labels).offset(0, *y)))
            };
            let active = active.as_ref().map(|(y, a, lit)| {
                let look = Look {
                    highlighted: *lit,
                    switch_animated: false,
                    ..look
                };
                boxed(row(a, look, &labels).offset(0, *y))
            });
            ZStack::new((
                Rectangle.foreground_color(Color::TRANSPARENT),
                slot(0),
                slot(1),
                slot(2),
                slot(3),
                slot(4),
                active,
            ))
            .with_alignment(Alignment::TopLeading)
            .frame_sized(WIDTH, HEIGHT)
            .with_alignment(Alignment::TopLeading)
            .clipped()
        },
    )
    .offset(X, Y)
}

/// The page.
pub fn view(s: &AlarmListState) -> impl View<Color, AlarmListState> + use<> {
    let l = &s.labels;
    let error = (!s.error.is_empty()).then(|| {
        let w = crate::scene::WIDTH - 2 * 288;
        label(elide(&INTER_30, &s.error, w).into_owned(), &INTER_30, ERROR)
            .centered_in(w, 88)
            .offset(288, 20)
    });
    let empty = s.rows.is_empty().then(|| {
        label(l.no_alarms.clone(), &INTER_40, TEXT_FAINT)
            .centered_in(crate::scene::WIDTH, 120)
            .offset(0, 300)
    });
    ZStack::new((
        Rectangle.foreground_color(BACKGROUND),
        back_button(l.clock.clone(), |s: &mut AlarmListState| {
            s.actions.push(ListAction::Back);
        })
        .frame_sized(240, 88)
        .offset(24, 20),
        button(
            l.new_alarm.clone(),
            ButtonKind::Primary,
            true,
            Some(IconKind::Plus),
            true,
            240,
            |s: &mut AlarmListState| s.actions.push(ListAction::Add),
        )
        .offset(crate::scene::WIDTH as i32 - 264, 20),
        error,
        empty,
        list(s),
    ))
    .with_alignment(Alignment::TopLeading)
}
