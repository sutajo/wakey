//! Editing one alarm (`alarm_page.slint`): time on two wheels, name,
//! weekdays, and rows that open the sound and name pages. Save saves,
//! Cancel throws the edits away. The app keeps the draft; the page reports
//! what was touched ([`AlarmAction`]) and runs its wheels' motion
//! ([`AlarmState::tick`]).
//!
//! ```text
//! ┌ Cancel ────────────────────────────────────────── Save ┐
//! │      05   44         │ Name                    Work │
//! │    [ 06 : 45 ]       │ Days                         │
//! │      07   46         │ (Mo)(Tu)(We)(Th)(Fr)(Sa)(Su) │
//! │                      │ Sound        Morning light   │
//! │ Rings in 9 h 14 min  │              ▮▮▮  < 10 s   › │
//! └──────────────────────────────────────────────────────┘
//! ```

use crate::color::Color;
use crate::controls::card_row;
use crate::font::{INTER_30, INTER_40, INTER_72};
use crate::icon::{IconKind, icon};
use crate::label::{Align, label};
use crate::text::elide;
use crate::theme::{BACKGROUND, CARD, ERROR, SURFACE, TEXT, TEXT_DIM, TEXT_FAINT, WARN};
use crate::wheel::{self, Step, WheelState};
use crate::widgets::{ButtonKind, button, chip, volume_bars};
use buoyant::view::prelude::*;

/// What was touched, for the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AlarmAction {
    /// A wheel row passed the middle (the click).
    Ticked,
    /// A wheel settled on another value.
    Edited,
    /// A weekday (0 Monday) switched on or off.
    DayToggled(usize, bool),
    EditName,
    OpenSound,
    Save,
    Cancel,
}

/// The page's fixed words, in the language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AlarmLabels {
    pub cancel: String,
    pub save: String,
    pub name: String,
    pub name_optional: String,
    pub days: String,
    pub choose_a_day: String,
    pub sound: String,
    /// Monday to Sunday, short.
    pub weekdays: [String; 7],
}

/// What the page shows.
#[derive(Clone, Debug, PartialEq)]
pub struct AlarmState {
    /// The time: the rows in the wheels' middle, also while they turn.
    pub hours: WheelState,
    pub minutes: WheelState,
    pub name: String,
    /// Monday to Sunday.
    pub days: [bool; 7],
    /// At least one day chosen (the app's).
    pub any_day: bool,
    /// The draft differs from the saved alarm: Save.
    pub changed: bool,
    /// "Rings in 9 h 14 min".
    pub relative: String,
    pub sound: String,
    /// Volume as 0–5 bars, fade-in as text ("10 s").
    pub volume_bars: u8,
    pub fade: String,
    /// Why saving failed, or empty.
    pub error: String,
    pub labels: AlarmLabels,
    /// What was touched since the app last looked.
    pub actions: Vec<AlarmAction>,
}

impl Default for AlarmState {
    fn default() -> Self {
        Self {
            hours: WheelState::new(24, 0),
            minutes: WheelState::new(60, 0),
            name: String::new(),
            days: [false; 7],
            any_day: false,
            changed: false,
            relative: String::new(),
            sound: String::new(),
            volume_bars: 0,
            fade: String::new(),
            error: String::new(),
            labels: AlarmLabels::default(),
            actions: Vec::new(),
        }
    }
}

impl AlarmState {
    /// The time on the wheels.
    pub fn time(&self) -> (u8, u8) {
        (self.hours.value() as u8, self.minutes.value() as u8)
    }

    /// A wheel moves by itself (after a flick): [`tick`](Self::tick) it
    /// every [`wheel::TICK`].
    pub fn moving(&self) -> bool {
        self.hours.moving() || self.minutes.moving()
    }

    /// One step of the wheels' motion.
    pub fn tick(&mut self) {
        let (h, m) = (self.hours.tick(), self.minutes.tick());
        self.report(h);
        self.report(m);
    }

    fn report(&mut self, step: Step) {
        for _ in 0..step.ticked {
            self.actions.push(AlarmAction::Ticked);
        }
        if step.edited.is_some() {
            self.actions.push(AlarmAction::Edited);
        }
    }
}

/// The time column: wheels and the colon centred in it.
const TIME_X: i32 = 40;
const TIME_W: u32 = 440;
const WHEELS_X: i32 = TIME_X + (TIME_W as i32 - 2 * wheel::WIDTH as i32 - 40) / 2;
const WHEELS_Y: i32 = 132;
/// The selection band behind the middle rows.
const BAND_Y: i32 = WHEELS_Y + 2 * wheel::ROW_H as i32;
/// The card: the rest of the width.
const CARD_X: i32 = TIME_X + TIME_W as i32 + 40;
const CARD_Y: i32 = 132;
const CARD_W: u32 = crate::scene::WIDTH - CARD_X as u32 - 24;
const CARD_H: u32 = 556;
/// A card row's value: from 200 px to 80 px before the card's edge.
const VALUE_X: i32 = 200;
const VALUE_W: u32 = CARD_W - 200 - 80;

/// The name row's value (or the hint that it is optional).
fn name_value(text: &str, color: Color) -> impl View<Color, AlarmState> + use<> {
    let text = elide(&INTER_40, text, VALUE_W).into_owned();
    label(text, &INTER_40, color)
        .size(Some(VALUE_W), Some(112))
        .align(Align::End, Align::Center)
        .offset(VALUE_X, 0)
        .frame_sized(CARD_W, 112)
        .with_alignment(Alignment::TopLeading)
}

/// The sound row's values: the title, and below it volume and fade-in at
/// the right (Slint's end-aligned row: bars, 8 px, icon, text, 16 apart).
fn sound_value(sound: &str, bars: u8, fade: &str) -> impl View<Color, AlarmState> + use<> {
    let title = elide(&INTER_40, sound, VALUE_W).into_owned();
    let fade_w = INTER_30.width(fade) as i32;
    let row_w = 55 + 16 + 8 + 16 + 36 + 16 + fade_w;
    let x = VALUE_X + VALUE_W as i32 - row_w;
    ZStack::new((
        label(title, &INTER_40, TEXT)
            .size(Some(VALUE_W), Some(56))
            .align(Align::End, Align::Center)
            .offset(VALUE_X, 24),
        volume_bars(bars).offset(x, 88 + (48 - 28) / 2),
        icon(IconKind::FadeIn, 36)
            .foreground_color(TEXT_DIM)
            .offset(x + 55 + 16 + 8 + 16, 88 + (48 - 36) / 2),
        label(fade.to_owned(), &INTER_30, TEXT_DIM)
            .size(None, Some(48))
            .align(Align::Start, Align::Center)
            .offset(x + row_w - fade_w, 88),
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(CARD_W, 160)
    .with_alignment(Alignment::TopLeading)
}

/// Seven chips across the card, 12 px apart; each touch flips its day.
fn chips(s: &AlarmState) -> impl View<Color, AlarmState> + use<> {
    let size = (CARD_W - 48 - 6 * 12) / 7;
    let chip_at = |i: usize| {
        chip(
            s.labels.weekdays[i].clone(),
            s.days[i],
            size,
            move |s: &mut AlarmState| {
                s.days[i] = !s.days[i];
                let on = s.days[i];
                s.actions.push(AlarmAction::DayToggled(i, on));
            },
        )
    };
    HStack::new((
        chip_at(0),
        chip_at(1),
        chip_at(2),
        chip_at(3),
        chip_at(4),
        chip_at(5),
        chip_at(6),
    ))
    .with_spacing(12)
}

fn card(s: &AlarmState) -> impl View<Color, AlarmState> + use<> {
    let (name, name_color) = if s.name.is_empty() {
        (s.labels.name_optional.clone(), TEXT_FAINT)
    } else {
        (s.name.clone(), TEXT)
    };
    let (sound, bars, fade) = (s.sound.clone(), s.volume_bars, s.fade.clone());
    ZStack::new((
        RoundedRectangle::new(28).foreground_color(CARD),
        card_row(
            s.labels.name.clone(),
            112,
            |s: &mut AlarmState| s.actions.push(AlarmAction::EditName),
            move || name_value(&name, name_color),
        )
        .frame_sized(CARD_W, 112),
        // Name, days and sound with even gaps between what they show; the
        // chips 32 px below the days' label.
        label(s.labels.days.clone(), &INTER_40, TEXT)
            .size(None, Some(56))
            .align(Align::Start, Align::Center)
            .offset(32, 164),
        chips(s).offset(24, 252),
        card_row(
            s.labels.sound.clone(),
            160,
            |s: &mut AlarmState| s.actions.push(AlarmAction::OpenSound),
            move || sound_value(&sound, bars, &fade),
        )
        .frame_sized(CARD_W, 160)
        .offset(0, 388),
    ))
    .with_alignment(Alignment::TopLeading)
    .frame_sized(CARD_W, CARD_H)
    .with_alignment(Alignment::TopLeading)
}

/// The page.
pub fn view(s: &AlarmState) -> impl View<Color, AlarmState> + use<> {
    let l = &s.labels;
    let (status, status_color) = if !s.error.is_empty() {
        (s.error.clone(), ERROR)
    } else if !s.any_day {
        (l.choose_a_day.clone(), WARN)
    } else {
        (s.relative.clone(), TEXT_DIM)
    };
    let on_wheel = |hours: bool| {
        move |s: &mut AlarmState, g, now| {
            let step = if hours {
                s.hours.gesture(g, now)
            } else {
                s.minutes.gesture(g, now)
            };
            s.report(step);
        }
    };
    ZStack::new((
        Rectangle.foreground_color(BACKGROUND),
        button(
            l.cancel.clone(),
            ButtonKind::Ghost,
            true,
            None,
            true,
            |s: &mut AlarmState| s.actions.push(AlarmAction::Cancel),
        )
        .frame_sized(240, 88)
        .offset(24, 20),
        button(
            l.save.clone(),
            ButtonKind::Primary,
            s.any_day && s.changed,
            None,
            true,
            |s: &mut AlarmState| s.actions.push(AlarmAction::Save),
        )
        .frame_sized(240, 88)
        .offset(crate::scene::WIDTH as i32 - 264, 20),
        RoundedRectangle::new(22)
            .foreground_color(SURFACE)
            .frame_sized(TIME_W, wheel::ROW_H)
            .offset(TIME_X, BAND_Y),
        wheel::wheel(&s.hours, on_wheel(true)).offset(WHEELS_X, WHEELS_Y),
        label(":".into(), &INTER_72, TEXT_FAINT)
            .centered_in(40, wheel::ROW_H)
            .offset(WHEELS_X + wheel::WIDTH as i32, BAND_Y),
        wheel::wheel(&s.minutes, on_wheel(false))
            .offset(WHEELS_X + wheel::WIDTH as i32 + 40, WHEELS_Y),
        // Its bottom on the card's bottom edge.
        label(status, &INTER_30, status_color)
            .centered_in(TIME_W, 48)
            .offset(TIME_X, CARD_Y + CARD_H as i32 - 48),
        card(s).offset(CARD_X, CARD_Y),
    ))
    .with_alignment(Alignment::TopLeading)
}
