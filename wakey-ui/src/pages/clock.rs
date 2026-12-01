//! The clock face (`clock_page.slint`): the time, the date, the next alarm
//! and, only when something is wrong, symbols for a missing speaker or
//! network, on a sky that follows the sun (colours from the app). Text other
//! than the digits is translucent white, readable on any sky. A tap fades
//! in a cogwheel at the top right (the app hides it again after 10 s): the
//! way to the settings.
//!
//! With photos on, a photo takes the sky's place: the firmware draws it
//! behind the page, and the sky fades out over it ([`ClockState::sky_alpha`]).
//!
//! The time is one character per [`roll`]: the spacing is the font's, and a
//! changed digit rolls without touching the others; a change of width
//! slides the rest over the roll's time. The date rolls as a whole.
//!
//! While an alarm rings, a tap snoozes (while snoozes are left) and the
//! button at the bottom stops it when held for 1.5 s (the app times it; the
//! page fills the button meanwhile).

use crate::color::Color;
use crate::font::{INTER_30, INTER_40, INTER_64, INTER_280};
use crate::gradient::{self, Gradient};
use crate::icon::{IconKind, icon};
use crate::label::{Align, label};
use crate::pointer::{Gesture, Pointer};
use crate::roll::{self, roll};
use crate::theme::{ACCENT, ACCENT_DARK, BACKGROUND, OUTLINE, SURFACE, TEXT};
use buoyant::if_view;
use buoyant::view::prelude::*;
use core::time::Duration;

/// Where the alarm is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlarmPhase {
    #[default]
    Idle,
    Ringing,
    Snoozed,
}

/// What was touched, for the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClockAction {
    /// A tap while idle: the cogwheel shows (the app hides it after 10 s).
    Tap,
    Snooze,
    /// The stop button was pressed (`true`) or let go before it filled.
    StopHeld(bool),
    /// The alarm line (idle).
    OpenAlarm,
    /// The cogwheel.
    OpenSettings,
}

/// The page's fixed words, in the language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClockLabels {
    pub stop_hint: String,
    pub hold_to_stop: String,
}

/// What the page shows.
#[derive(Clone, Debug, PartialEq)]
pub struct ClockState {
    /// "07:38", one character per roll; the seconds the same ("05").
    pub time: String,
    pub seconds: String,
    /// "Monday, 9 November 2026"
    pub date: String,
    /// The next alarm ("Tomorrow 06:30"), or until when it is snoozed.
    pub alarm: String,
    /// No USB speaker (alarms play on the built-in one), no network.
    pub no_speaker: bool,
    pub no_network: bool,
    /// The sky at 0, 25, 50, 75 and 100 % of the height.
    pub sky: [Color; 5],
    /// The horizon is too light for white text: the bottom line is dark.
    pub bottom_light: bool,
    /// How much of the sky covers the photo behind the page: 1 no photo,
    /// 0 only the photo.
    pub sky_alpha: f32,
    pub phase: AlarmPhase,
    pub snoozes_left: u8,
    /// What a tap does while ringing, with the snoozes left.
    pub snooze_hint: String,
    /// The cogwheel is shown (the page's, hidden by the app).
    pub cog_shown: bool,
    /// The stop button is held (the page's).
    pub stop_held: bool,
    pub labels: ClockLabels,
    /// What was touched since the app last looked.
    pub actions: Vec<ClockAction>,
}

impl Default for ClockState {
    fn default() -> Self {
        Self {
            time: "--:--".into(),
            seconds: "--".into(),
            date: String::new(),
            alarm: String::new(),
            no_speaker: false,
            no_network: false,
            sky: [
                Color::hex(0x0b0520),
                Color::hex(0x10072c),
                Color::hex(0x1a0b40),
                Color::hex(0x2a1260),
                Color::hex(0x45208e),
            ],
            bottom_light: false,
            sky_alpha: 1.0,
            phase: AlarmPhase::Idle,
            snoozes_left: 0,
            snooze_hint: String::new(),
            cog_shown: false,
            stop_held: false,
            labels: ClockLabels::default(),
            actions: Vec::new(),
        }
    }
}

/// The screen.
const W: u32 = crate::scene::WIDTH;
const H: u32 = crate::scene::HEIGHT;
/// The time's row: its top and height; the seconds' box beside it.
const TIME_Y: i32 = 80;
const TIME_H: u32 = 360;
const SECONDS_W: u32 = 120;
/// The stop button.
const STOP_W: u32 = 360;
const STOP_H: u32 = 96;
/// How long the stop button takes to fill.
const STOP_HOLD: Duration = Duration::from_millis(1500);

/// The time: HH:MM large, seconds small to the right on the same
/// baseline, the row centred.
fn time_row(s: &ClockState) -> impl View<Color, ClockState> + use<> {
    let faint = TEXT.with_opacity(0.45);
    let mut chars = s.time.chars().map(|c| c.to_string());
    let mut digit = move || {
        let c = chars.next().unwrap_or_default();
        let color = if c == ":" { faint } else { TEXT };
        roll(c, &INTER_280, TIME_H).color(color)
    };
    let mut secs = s.seconds.chars().map(|c| c.to_string());
    let mut second = move || roll(secs.next().unwrap_or_default(), &INTER_64, 72).color(faint);
    let seconds = ZStack::new((HStack::new((second(), second())).offset(10, 212),))
        .with_alignment(Alignment::TopLeading)
        .frame_sized(SECONDS_W, TIME_H)
        .with_alignment(Alignment::TopLeading);
    HStack::new((digit(), digit(), digit(), digit(), digit(), seconds))
        // A digit of another width slides the others over the roll's time
        // (Slint's `animate natural`).
        .animated(Animation::ease_out(roll::DURATION), s.time.clone())
        .frame_sized(W, TIME_H)
        .offset(0, TIME_Y)
}

/// Bottom middle: the alarm icon and the next alarm.
fn alarm_line(s: &ClockState, color: Color) -> impl View<Color, ClockState> + use<> {
    HStack::new((
        icon(IconKind::Alarm, 40).foreground_color(color),
        label(s.alarm.clone(), &INTER_40, color)
            .size(None, Some(72))
            .align(Align::Start, Align::Center),
    ))
    .with_spacing(16)
    .frame_sized(W, 72)
    .offset(0, H as i32 - 104)
}

/// Bottom right: what is missing, right-aligned, 24 px apart.
fn symbols(s: &ClockState, color: Color) -> impl View<Color, ClockState> + use<> {
    let right = W as i32 - 40;
    let second_x = right - 40;
    let first_x = if s.no_speaker && s.no_network {
        second_x - 24 - 40
    } else {
        second_x
    };
    let y = H as i32 - 104 + (72 - 40) / 2;
    let speaker = s.no_speaker.then(|| {
        icon(IconKind::NoSpeaker, 40)
            .foreground_color(color)
            .offset(first_x, y)
    });
    let network = s.no_network.then(|| {
        icon(IconKind::NoNetwork, 40)
            .foreground_color(color)
            .offset(second_x, y)
    });
    ZStack::new((speaker, network)).with_alignment(Alignment::TopLeading)
}

/// A rounded button face with its outline, `STOP_W` × `STOP_H`.
fn stop_face(fill: Color) -> impl View<Color, ClockState> + use<> {
    ZStack::new((
        RoundedRectangle::new(48).foreground_color(fill),
        RoundedRectangle::new(48)
            .stroked(2)
            .foreground_color(OUTLINE),
    ))
    .frame_sized(STOP_W, STOP_H)
}

/// Stop, in the alarm line's place: held, the accent fills it from the left
/// (the face again, uncovered by a growing clip, so it keeps its round
/// ends); let go, it is empty at once.
fn stop_button(s: &ClockState) -> impl View<Color, ClockState> + use<> {
    let held = s.stop_held;
    let text = s.labels.hold_to_stop.clone();
    Pointer::new(
        |s: &mut ClockState, g, _| {
            let held = match g {
                Gesture::Down(_) => true,
                Gesture::Up(_) | Gesture::Cancel => false,
                Gesture::Move(_) => return,
            };
            if s.stop_held != held {
                s.stop_held = held;
                s.actions.push(ClockAction::StopHeld(held));
            }
        },
        move |_| {
            let ms = if held { STOP_HOLD } else { Duration::ZERO };
            ZStack::new((
                stop_face(SURFACE),
                ZStack::new((stop_face(ACCENT_DARK),))
                    .with_alignment(Alignment::TopLeading)
                    .frame_sized(if held { STOP_W } else { 0 }, STOP_H)
                    .with_alignment(Alignment::TopLeading)
                    .clipped()
                    .animated(Animation::linear(ms), held),
                label(text.clone(), &INTER_30, TEXT).centered_in(STOP_W, STOP_H),
            ))
            .with_alignment(Alignment::TopLeading)
            .frame_sized(STOP_W, STOP_H)
        },
    )
    .offset((W - STOP_W) as i32 / 2, H as i32 - 116)
}

/// A transparent area that acts when touched (the slide starts at once).
fn hot_area<A>(w: u32, h: u32, action: A) -> impl View<Color, ClockState> + use<A>
where
    A: Fn(&mut ClockState),
{
    Button::new(action, move |_| {
        Rectangle
            .foreground_color(Color::TRANSPARENT)
            .frame_sized(w, h)
    })
    .acting_on_press()
}

/// The page.
pub fn view(s: &ClockState) -> impl View<Color, ClockState> + use<> {
    let idle = s.phase == AlarmPhase::Idle;
    let ringing = s.phase == AlarmPhase::Ringing;
    let soft = TEXT.with_opacity(0.72);
    // A photo is darkened when converted: the bottom line stays white.
    let bottom_light = s.bottom_light && s.sky_alpha >= 0.5;
    let alarm_color = if bottom_light {
        BACKGROUND.with_opacity(0.72)
    } else {
        soft
    };
    let symbol_color = if bottom_light { ACCENT_DARK } else { ACCENT };
    let sky = Gradient::even(&s.sky.map(|c| c.with_opacity(s.sky_alpha)));
    // The whole screen, under everything else: idle, a tap shows the
    // cogwheel; ringing, it snoozes (while snoozes are left).
    let tappable = idle || (ringing && s.snoozes_left > 0);
    let screen_tap = Button::new(
        move |s: &mut ClockState| {
            if !tappable {
                return;
            }
            if idle {
                s.cog_shown = true;
                s.actions.push(ClockAction::Tap);
            } else {
                s.actions.push(ClockAction::Snooze);
            }
        },
        |_| Rectangle.foreground_color(Color::TRANSPARENT),
    );
    // Under the time: the date; while an alarm is active, what a tap does,
    // or until when it is snoozed (the stop button has the alarm line's
    // place).
    let line = if idle {
        s.date.clone()
    } else if !ringing {
        s.alarm.clone()
    } else if s.snoozes_left > 0 {
        s.snooze_hint.clone()
    } else {
        s.labels.stop_hint.clone()
    };
    let date = roll(line, &INTER_40, 64)
        .width(W)
        .align(HorizontalTextAlignment::Center)
        .color(soft)
        .offset(0, 440);
    // Top right: the cogwheel, in the date's translucent white; it fades in
    // and out.
    let cog_on = s.cog_shown && idle;
    let cog = icon(IconKind::Settings, 56)
        .foreground_color(TEXT.with_opacity(if cog_on { 0.72 } else { 0.0 }))
        .animated(
            Animation::ease_in_out(Duration::from_millis(if cog_on { 250 } else { 600 })),
            cog_on,
        )
        .offset(W as i32 - 40 - 56, 40);
    ZStack::new((
        gradient::view(&sky),
        screen_tap,
        time_row(s),
        date,
        ZStack::new((
            if_view!((idle) { alarm_line(s, alarm_color) }),
            // The alarm line opens the alarm list.
            if_view!((idle) {
                hot_area(W - 2 * 280, 136, |s: &mut ClockState| {
                    s.actions.push(ClockAction::OpenAlarm);
                })
                .offset(280, H as i32 - 136)
            }),
        ))
        .with_alignment(Alignment::TopLeading),
        cog,
        if_view!((cog_on) {
            hot_area(136, 136, |s: &mut ClockState| {
                s.actions.push(ClockAction::OpenSettings);
            })
            .offset(W as i32 - 136, 0)
        }),
        symbols(s, symbol_color),
        if_view!((!idle) { stop_button(s) }),
    ))
    .with_alignment(Alignment::TopLeading)
}
