//! The sound page's view model (`wakey_ui::pages::sound`, on buoyant):
//! sound, volume and fade-in of the alarm being edited (the draft), and a
//! preview on the speaker.
//!
//! - [`tidal`]: the TIDAL tab: the login (QR code of the device code link,
//!   [`crate::tidal`]), then the playlist's tracks.
//! - [`airdrop`]: the Files tab receives new sound files by AirDrop while it
//!   shows ([`crate::airdrop`]): its note ends the list, a file arriving is
//!   a row above it.
//! - [`rows`]: the list as the list layer scrolls it.
//!
//! What the list layer and the handlers read of the page (its rows, tabs
//! and scroll positions) is kept here, in [`SoundPageState`], and posted to
//! the page.

mod airdrop;
mod rows;
mod tidal;

use super::pages::{self, UiState};
use super::screens::{AppWindow, Page};
use super::{Ctx, alarm_page, show_page, texts};
use crate::sounds::{self, SoundFile};
use crate::tidal::TrackStatus;
use crate::ui::timer::{Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use wakey_core::alarm::Sound;
use wakey_ui::pages::sound::{
    self as page, SoundAction, SoundLabels, SoundRow, SoundRowKind, SoundTab, TidalView,
};
use wakey_ui::picture::PictureId;

pub use rows::layer;

/// Fade-in choices (the pills), seconds.
const FADES: [u16; 4] = [0, 10, 30, 60];
/// The scrolling texts' clock steps this often.
const MARQUEE_STEP: Duration = Duration::from_millis(25);

/// What the sound page keeps (in [`Ctx`]).
#[derive(Default)]
pub struct SoundPageState {
    /// `sounds/` as listed when the page opened or a file arrived.
    files: RefCell<Vec<SoundFile>>,
    /// The sound each row of the Files tab stands for.
    file_choices: RefCell<Vec<Sound>>,
    /// The same for the TIDAL tab's rows.
    tidal_choices: RefCell<Vec<Sound>>,
    /// Follows TIDAL's state while the TIDAL tab is open.
    tidal_timer: Timer,
    /// Album covers read from the card, by cover id (RGB565, 88 px: ~15
    /// KiB each).
    covers: RefCell<HashMap<String, PictureId>>,
    /// Polls AirDrop's state while the Files tab is open.
    airdrop_timer: Timer,
    /// What the Files tab shows of AirDrop: its state and the files' version.
    airdrop_shown: RefCell<Option<(crate::airdrop::State, u32)>>,
    /// The page as posted: what the list layer and the handlers read.
    tab: Cell<SoundTab>,
    shown_tab: Cell<SoundTab>,
    rows: RefCell<Vec<SoundRow>>,
    tidal_rows: RefCell<Vec<SoundRow>>,
    files_scroll: Cell<i32>,
    tidal_scroll: Cell<i32>,
    tidal_view: Cell<TidalView>,
    tidal_code: RefCell<String>,
    tidal_qr: Cell<Option<PictureId>>,
    layer_active: Cell<bool>,
    /// The scrolling texts' clock (ms, wraps hourly), and when it last
    /// stepped.
    marquee_ms: Cell<u32>,
    marquee_at: Cell<Option<Instant>>,
    marquee_timer: Timer,
}

thread_local! {
    /// The context, for the page's timers.
    static CTX: RefCell<Weak<Ctx>> = const { RefCell::new(Weak::new()) };
}

/// Runs `f` with the context, if it is still there.
fn with_ctx(f: impl FnOnce(&Ctx)) {
    if let Some(ctx) = CTX.with(|c| c.borrow().upgrade()) {
        f(&ctx);
    }
}

/// Shows the page for the draft.
pub fn open(window: &AppWindow, ctx: &Ctx) {
    *ctx.sound.files.borrow_mut() = sounds::list();
    let (tab, volume, fade) = {
        let cfg = ctx.draft.borrow();
        let tab = match cfg.sound {
            Sound::TidalTrack(_) | Sound::TidalRandom => SoundTab::Tidal,
            _ => SoundTab::Files,
        };
        let fade = FADES
            .iter()
            .enumerate()
            .min_by_key(|(_, f)| f.abs_diff(cfg.fade_in_s))
            .map_or(1, |(i, _)| i);
        (tab, cfg.volume, fade)
    };
    let s = &ctx.sound;
    s.tab.set(tab);
    s.shown_tab.set(tab);
    s.files_scroll.set(0);
    s.tidal_scroll.set(0);
    s.layer_active.set(false);
    pages::post(move |s: &mut UiState| {
        let p = &mut s.sound;
        p.tab = tab;
        p.shown_tab = tab;
        p.files_scroll = 0;
        p.tidal_scroll = 0;
        p.layer_active = false;
        p.volume = volume;
        p.fade = fade;
        p.previewing = false;
    });
    select_tidal(ctx);
    fill_rows(ctx);
    tidal::tab(ctx, tab == SoundTab::Tidal);
    airdrop::files_tab(ctx, tab == SoundTab::Files);
    s.marquee_at.set(None);
    s.marquee_timer
        .start(TimerMode::Repeated, MARQUEE_STEP, || with_ctx(marquee_step));
    show_page(window, ctx, Page::Sound);
}

/// The page is left (`super::show_page`): TIDAL's tab and AirDrop close,
/// a preview stops.
pub fn leave(ctx: &Ctx) {
    tidal::tab(ctx, false);
    airdrop::files_tab(ctx, false);
    ctx.sound.marquee_timer.stop();
    ctx.alarm.borrow_mut().stop_preview();
}

/// The scrolling texts' clock: adds the time since its last step (paused
/// while the list layer moves the list; after a pause one step, so the
/// texts go on from where they stood). The page is told only while a row
/// in view scrolls.
fn marquee_step(ctx: &Ctx) {
    let s = &ctx.sound;
    if s.layer_active.get() {
        s.marquee_at.set(None);
        return;
    }
    let now = Instant::now();
    let dt = s
        .marquee_at
        .replace(Some(now))
        .map(|t| now.duration_since(t).as_millis() as u32)
        .filter(|&dt| dt > 0 && dt < 100)
        .unwrap_or(MARQUEE_STEP.as_millis() as u32);
    let ms = (s.marquee_ms.get() + dt) % 3_600_000;
    s.marquee_ms.set(ms);
    let tab = s.shown_tab.get();
    let (rows, scroll) = match tab {
        SoundTab::Files => (s.rows.borrow(), s.files_scroll.get()),
        SoundTab::Tidal => (s.tidal_rows.borrow(), s.tidal_scroll.get()),
    };
    let first = (scroll.max(0) / page::PITCH as i32) as usize;
    if rows
        .iter()
        .skip(first)
        .take(5)
        .any(|r| page::sub_scrolls(r, tab))
    {
        pages::post(move |s: &mut UiState| s.sound.marquee_ms = ms);
    }
}

/// Tells TIDAL which tracks to have on the card: those of the saved
/// alarms and the one picked in the alarm being edited.
pub fn select_tidal(ctx: &Ctx) {
    let draft = ctx.draft.borrow().sound.clone();
    let alarm = ctx.alarm.borrow();
    let sounds: Vec<&Sound> = alarm
        .alarms()
        .iter()
        .map(|a| &a.sound)
        .chain(std::iter::once(&draft))
        .collect();
    let ids = sounds.iter().filter_map(|s| tidal_id(s)).collect();
    let all = sounds.iter().any(|s| **s == Sound::TidalRandom);
    ctx.tidal.set_selected(ids, all, tidal_id(&draft));
}

/// The TIDAL track id of `sound`, if it is one.
fn tidal_id(sound: &Sound) -> Option<u64> {
    match sound {
        Sound::TidalTrack(id) => id.parse().ok(),
        _ => None,
    }
}

/// Saving: only after a change, and with at least one day.
fn update_can_save(ctx: &Ctx) {
    let can_save = ctx.draft.borrow().any_day() && alarm_page::changed(ctx);
    pages::post(move |s: &mut UiState| s.sound.can_save = can_save);
}

/// Fills both tabs' lists (both ready when the tab changes).
fn fill_rows(ctx: &Ctx) {
    update_can_save(ctx);
    fill_list(ctx, SoundTab::Files);
    fill_list(ctx, SoundTab::Tidal);
}

/// A row of the list for `sound`, as chosen or not in the draft.
fn row(title: &str, sub: &str, sound: &Sound, selected: &Sound, kind: SoundRowKind) -> SoundRow {
    SoundRow {
        title: title.into(),
        sub: sub.into(),
        selected: sound == selected,
        kind,
        ..SoundRow::default()
    }
}

/// The "Random" row of a tab, standing for `sound`.
fn random_choice(sound: Sound, selected: &Sound) -> (SoundRow, Sound) {
    let texts = &texts::get().sound;
    let row = row(
        &texts.random,
        &texts.random_note,
        &sound,
        selected,
        SoundRowKind::Random,
    );
    (row, sound)
}

/// The Files tab's choices: each row and the sound it stands for. The
/// built-in tone is only the fallback (a sound that cannot be played),
/// never a choice of its own.
fn file_choices(ctx: &Ctx, selected: &Sound) -> Vec<(SoundRow, Sound)> {
    let files = ctx.sound.files.borrow();
    let mut choices = Vec::new();
    // Only with a choice: with one file it is that file, without any only
    // the built-in tone. Kept while the alarm being edited has it.
    if files.len() > 1 || (files.len() == 1 && *selected == Sound::RandomFile) {
        choices.push(random_choice(Sound::RandomFile, selected));
    }
    choices.extend(files.iter().map(|f| {
        let sound = Sound::File(f.path.clone());
        (
            row(&f.title, "", &sound, selected, SoundRowKind::File),
            sound,
        )
    }));
    choices
}

/// Sets a tab's rows, here and on the page.
fn set_rows(ctx: &Ctx, tab: SoundTab, rows: Vec<SoundRow>) {
    let s = &ctx.sound;
    let mine = match tab {
        SoundTab::Files => &s.rows,
        SoundTab::Tidal => &s.tidal_rows,
    };
    if *mine.borrow() == rows {
        return;
    }
    mine.borrow_mut().clone_from(&rows);
    pages::post(move |s: &mut UiState| match tab {
        SoundTab::Files => s.sound.rows = rows,
        SoundTab::Tidal => s.sound.tidal_rows = rows,
    });
}

/// Sets a tab's scroll position, here and on the page.
fn set_scroll(ctx: &Ctx, tab: SoundTab, scroll: i32) {
    let s = &ctx.sound;
    match tab {
        SoundTab::Files => s.files_scroll.set(scroll),
        SoundTab::Tidal => s.tidal_scroll.set(scroll),
    }
    pages::post(move |s: &mut UiState| match tab {
        SoundTab::Files => s.sound.files_scroll = scroll,
        SoundTab::Tidal => s.sound.tidal_scroll = scroll,
    });
}

/// Fills one tab's list.
fn fill_list(ctx: &Ctx, tab: SoundTab) {
    let selected = ctx.draft.borrow().sound.clone();
    let choices = if tab == SoundTab::Files {
        file_choices(ctx, &selected)
    } else {
        tidal::choices(ctx, &selected)
    };
    let (mut rows, sounds): (Vec<SoundRow>, Vec<Sound>) = choices.into_iter().unzip();
    // After the choices, so a row's index still finds its sound.
    if tab == SoundTab::Files {
        rows.extend(airdrop::rows(ctx));
    }
    // A shorter list may leave the view past its end.
    let max = (rows.len() as i32 * page::PITCH as i32 - page::LIST_H as i32).max(0);
    let scroll = match tab {
        SoundTab::Files => ctx.sound.files_scroll.get(),
        SoundTab::Tidal => ctx.sound.tidal_scroll.get(),
    };
    if scroll > max {
        set_scroll(ctx, tab, max);
    }
    if tab == SoundTab::Files {
        *ctx.sound.file_choices.borrow_mut() = sounds;
    } else {
        *ctx.sound.tidal_choices.borrow_mut() = sounds;
    }
    set_rows(ctx, tab, rows);
}

/// Gives the page its words and the card's corner caps.
pub fn start(ctx: &Rc<Ctx>) {
    CTX.with(|c| *c.borrow_mut() = Rc::downgrade(ctx));
    let l = &texts::get().labels;
    let labels = SoundLabels {
        alarm: l.alarm.clone(),
        save: l.save.clone(),
        files: l.files.clone(),
        volume: l.volume.clone(),
        fade_in: l.fade_in.clone(),
        off: l.off.clone(),
        preview: l.preview.clone(),
        stop: l.stop.clone(),
        tidal_scan: l.tidal_scan.clone(),
    };
    let caps = wakey_ui::picture::corner_caps(page::CORNER_RADIUS, wakey_ui::theme::BACKGROUND);
    pages::post(move |s: &mut UiState| {
        s.sound.labels = labels;
        s.sound.caps = Some(caps);
    });
}

/// What the page did.
pub fn on_action(ctx: &Ctx, action: SoundAction) {
    let Some(window) = ctx.window.upgrade() else {
        return;
    };
    match action {
        SoundAction::Back => {
            alarm_page::fill(ctx);
            show_page(&window, ctx, Page::Alarm);
        }
        SoundAction::Save => alarm_page::save(&window, ctx),
        SoundAction::SelectTab(tab) => {
            // The highlight slides now; the list changes when it has
            // arrived (its repaint would stall the slide). Both lists are
            // filled.
            ctx.sound.tab.set(tab);
            tidal::tab(ctx, tab == SoundTab::Tidal);
            airdrop::files_tab(ctx, tab == SoundTab::Files);
            Timer::single_shot(Duration::from_millis(200), move || {
                with_ctx(|ctx| {
                    if ctx.sound.tab.get() == tab {
                        ctx.sound.shown_tab.set(tab);
                        pages::post(move |s: &mut UiState| s.sound.shown_tab = tab);
                    }
                });
            });
        }
        SoundAction::Select(i) => {
            let choices = match ctx.sound.shown_tab.get() {
                SoundTab::Tidal => ctx.sound.tidal_choices.borrow(),
                SoundTab::Files => ctx.sound.file_choices.borrow(),
            };
            let Some(sound) = choices.get(i).cloned() else {
                return;
            };
            drop(choices);
            if let Some(id) = tidal_id(&sound) {
                // A failed download cannot be the alarm's sound.
                if ctx.tidal.track_status(id) == TrackStatus::Failed {
                    return;
                }
                // Not on the card: downloaded next, before others.
                ctx.tidal.prefer(id);
            }
            ctx.draft.borrow_mut().sound = sound;
            select_tidal(ctx);
            fill_rows(ctx);
            // A running preview switches to the new sound.
            let previewing = ctx.alarm.borrow().is_previewing();
            if previewing {
                let cfg = ctx.draft.borrow().clone();
                ctx.alarm.borrow_mut().preview(&cfg, &ctx.tidal);
            }
        }
        SoundAction::Volume(v) => {
            let v = v.min(100);
            ctx.draft.borrow_mut().volume = v;
            ctx.alarm.borrow_mut().preview_volume(v);
            update_can_save(ctx);
        }
        SoundAction::Fade(i) => {
            if let Some(&f) = FADES.get(i) {
                ctx.draft.borrow_mut().fade_in_s = f;
            }
            update_can_save(ctx);
        }
        SoundAction::Preview => {
            let previewing = ctx.alarm.borrow().is_previewing();
            if previewing {
                ctx.alarm.borrow_mut().stop_preview();
            } else {
                let cfg = ctx.draft.borrow().clone();
                ctx.alarm.borrow_mut().preview(&cfg, &ctx.tidal);
            }
            let now = ctx.alarm.borrow().is_previewing();
            pages::post(move |s: &mut UiState| s.sound.previewing = now);
        }
    }
}
