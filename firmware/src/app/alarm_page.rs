//! The alarm page's view model (`wakey_ui::pages::alarm`, on buoyant):
//! edits a draft of one alarm ([`super::Ctx::draft`]), shared with the sound
//! and name pages. The wheels and chips keep their own state and report
//! changes; saving hands the draft to [`AlarmClock::save`] (written to
//! `config.json`, then in effect), cancelling drops it.

use super::alarm::AlarmClock;
use super::pages::{self, UiState};
use super::screens::{AppWindow, Page};
use super::{Ctx, alarm_list, name_page, show_page, sound_page, texts};
use crate::clock;
use wakey_core::alarm::AlarmConfig;
use wakey_core::lang::fill as fill_text;
use wakey_ui::pages::alarm::{AlarmAction, AlarmLabels};
use wakey_ui::wheel::WheelState;

/// Shows the page for `cfg` (id 0: a new alarm).
pub fn open(window: &AppWindow, ctx: &Ctx, cfg: AlarmConfig) {
    // The wheels click: the speaker starts now, not at the first click.
    ctx.click.wake();
    // Wi-Fi up and the TIDAL playlist synced before the sound page opens.
    ctx.tidal.warm();
    let (hour, minute) = (i32::from(cfg.hour), i32::from(cfg.minute));
    let days = cfg.weekdays.map(|d| d != 0);
    pages::post(move |s: &mut UiState| {
        let a = &mut s.alarm;
        a.hours = WheelState::new(24, hour);
        a.minutes = WheelState::new(60, minute);
        a.days = days;
        a.error.clear();
        a.actions.clear();
    });
    *ctx.original.borrow_mut() = (cfg.id != 0).then(|| cfg.clone());
    *ctx.draft.borrow_mut() = cfg;
    fill(ctx);
    show_page(window, ctx, Page::Alarm);
}

/// Everything derived from the draft: name, sound, volume, "Rings in".
pub fn fill(ctx: &Ctx) {
    let cfg = ctx.draft.borrow();
    let name = cfg.name.as_str().to_owned();
    let any_day = cfg.any_day();
    let changed = changed(ctx);
    let sound = texts::sound_title(&cfg.sound);
    let bars = cfg.volume.div_ceil(20);
    let fade = fade_text(cfg.fade_in_s);
    let relative = relative(&ctx.alarm.borrow(), &cfg);
    pages::post(move |s: &mut UiState| {
        let a = &mut s.alarm;
        a.name = name;
        a.any_day = any_day;
        a.changed = changed;
        a.sound = sound;
        a.volume_bars = bars;
        a.fade = fade;
        a.relative = relative;
    });
}

/// The draft differs from the alarm as saved (a new alarm always does);
/// switched on or off does not count (the list's switch does that).
pub fn changed(ctx: &Ctx) -> bool {
    let draft = ctx.draft.borrow();
    match &*ctx.original.borrow() {
        Some(saved) => {
            AlarmConfig {
                enabled: saved.enabled,
                ..draft.clone()
            } != *saved
        }
        None => true,
    }
}

/// Save (alarm and sound page): saves the draft, switched on, and shows
/// the list; an error stays on the alarm page.
pub fn save(window: &AppWindow, ctx: &Ctx) {
    // Saving a changed alarm means it should ring: switched on.
    let cfg = AlarmConfig {
        enabled: true,
        ..ctx.draft.borrow().clone()
    };
    let result = ctx.alarm.borrow_mut().save(cfg);
    // The saved alarms decide which TIDAL tracks stay on the card.
    sound_page::select_tidal(ctx);
    match result {
        Ok(()) => {
            alarm_list::refresh(window, &ctx.alarm.borrow());
            show_page(window, ctx, Page::AlarmList);
        }
        Err(e) => {
            log::error!("alarm page: saving: {e}");
            fill(ctx);
            let error = texts::get().alarm.save_failed.clone();
            pages::post(move |s: &mut UiState| s.alarm.error = error);
            show_page(window, ctx, Page::Alarm);
        }
    }
}

/// Gives the page its fixed words.
pub fn start() {
    let t = texts::get();
    let l = &t.labels;
    let labels = AlarmLabels {
        cancel: l.cancel.clone(),
        save: l.save.clone(),
        name: l.name.clone(),
        name_optional: l.name_optional.clone(),
        days: l.days.clone(),
        choose_a_day: l.choose_a_day.clone(),
        sound: l.sound.clone(),
        weekdays: t.weekdays_short.clone(),
    };
    pages::post(move |s: &mut UiState| s.alarm.labels = labels);
}

/// What the page did; `(hour, minute)` the wheels' time then (the rows in
/// their middle, also while one still turns).
pub fn on_action(ctx: &Ctx, action: AlarmAction, (hour, minute): (u8, u8)) {
    let Some(window) = ctx.window.upgrade() else {
        return;
    };
    {
        let mut cfg = ctx.draft.borrow_mut();
        cfg.hour = hour.min(23);
        cfg.minute = minute.min(59);
    }
    match action {
        AlarmAction::Ticked => ctx.click.click(),
        AlarmAction::Edited => fill(ctx),
        AlarmAction::DayToggled(day, on) => {
            if let Some(d) = ctx.draft.borrow_mut().weekdays.get_mut(day) {
                *d = u8::from(on);
            }
            fill(ctx);
        }
        AlarmAction::EditName => name_page::open(&window, ctx),
        AlarmAction::OpenSound => sound_page::open(&window, ctx),
        AlarmAction::Cancel => show_page(&window, ctx, Page::AlarmList),
        AlarmAction::Save => save(&window, ctx),
    }
}

/// The fade-in as the sound row shows it.
fn fade_text(fade_in_s: u16) -> String {
    if fade_in_s == 0 {
        texts::get().labels.off.clone()
    } else {
        format!("{fade_in_s} s")
    }
}

/// "Rings in 9 h 14 min"
fn relative(alarm: &AlarmClock, cfg: &AlarmConfig) -> String {
    if !cfg.any_day() {
        return String::new();
    }
    let enabled = AlarmConfig {
        enabled: true,
        ..cfg.clone()
    };
    let texts = texts::get();
    let Some(next) = alarm.next_of(&enabled) else {
        return texts.alarm.rings_never.clone();
    };
    // Whole minutes, rounded up (06:29:30 → 06:30 is "1 min").
    let minutes = (clock::unix(&next) - clock::moment().unix + 59) / 60;
    fill_text(&texts.alarm.rings_in, &[("time", &texts.duration(minutes))])
}
