//! The settings page's view model (`wakey_ui::pages::settings`, on
//! buoyant): tabs on the left, the chosen tab's settings as rows of a name
//! and a value. Opened by the cogwheel the clock page shows after a tap.
//! The values are read-only: what `config.json` says, and the Wi-Fi's
//! state (refreshed every second while shown).
//!
//! The Photos tab sets the clock face's background (`app::background`):
//! photos on or off and how often they change (saved in `config.json`),
//! and the first photos as a strip that opens the photo grid
//! (`app::photo_page`), those still being prepared with how far they are.
//! While it is shown, AirDrop takes photos.

use super::background::CHANGE_MIN;
use super::pages::{self, UiState};
use super::screens::{AppWindow, Clock, Page};
use super::{Ctx, show_page, texts};
use crate::airdrop;
use crate::net::{Status, Wifi};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::fmt::Display;
use std::rc::Rc;
use std::time::Duration;
use wakey_core::config::{Config, DisplayConfig, PowerConfig, SleepWhen};
use wakey_core::lang::fill;
use wakey_core::sky::Location;
use wakey_ui::pages::settings::{
    SettingRow, SettingsAction, SettingsLabels, SettingsTab, StripItem,
};
use wakey_ui::picture::{self, PictureId};

/// What the page shows of `config.json` (as read at start).
pub struct Shown {
    power: PowerConfig,
    display: DisplayConfig,
    ssid: Option<String>,
    sync_interval_h: u16,
    time_zone: String,
    location: Location,
}

impl Shown {
    pub fn new(config: &Config) -> Self {
        Self {
            power: config.power.clone(),
            display: config.display.clone(),
            ssid: config.wifi.as_ref().map(|w| w.ssid.clone()),
            sync_interval_h: config.sync_interval_h,
            time_zone: config.time_zone.clone(),
            location: config.location,
        }
    }
}

/// What the rows are made from.
struct Source {
    shown: Shown,
    wifi: Wifi,
}

thread_local! {
    static SOURCE: RefCell<Option<Rc<Source>>> = const { RefCell::new(None) };
    /// The tab shown.
    static TAB: Cell<SettingsTab> = const { Cell::new(SettingsTab::Display) };
    /// The rows last shown (unchanged rows are not posted again).
    static ROWS: RefCell<Vec<SettingRow>> = const { RefCell::new(Vec::new()) };
}

/// The tab shown (the idle timeout lets the Photos tab wait longer).
pub fn tab() -> SettingsTab {
    TAB.get()
}

/// Connects the clock page's cogwheel; returns the page's once-a-second
/// refresh (keep it).
pub fn start(window: &AppWindow, ctx: &Rc<Ctx>, shown: Shown, wifi: Wifi) -> Timer {
    SOURCE.with(|s| *s.borrow_mut() = Some(Rc::new(Source { shown, wifi })));
    let labels = labels();
    pages::post(move |s: &mut UiState| s.settings.labels = labels);
    window
        .global::<Clock>()
        .on_open_settings(ctx.with(|window, ctx| {
            // Opens on the first tab, as the alarm list opens at its top.
            show_tab(ctx, SettingsTab::Display);
            show_page(window, ctx, Page::Settings);
        }));
    let timer = Timer::default();
    timer.start(
        TimerMode::Repeated,
        Duration::from_secs(1),
        ctx.with(|window, ctx| {
            if window.get_page() == Page::Settings {
                show_tab(ctx, TAB.get());
            }
        }),
    );
    timer
}

/// What the page did.
pub fn on_action(ctx: &Ctx, action: SettingsAction) {
    let Some(window) = ctx.window.upgrade() else {
        return;
    };
    match action {
        SettingsAction::Back => show_page(&window, ctx, Page::Clock),
        SettingsAction::SelectTab(tab) => show_tab(ctx, tab),
        SettingsAction::PhotosToggled(on) => {
            let mut cfg = ctx.background.get();
            cfg.photos = on;
            save(ctx, cfg);
        }
        SettingsAction::PhotosChange(i) => {
            let mut cfg = ctx.background.get();
            cfg.change_min = CHANGE_MIN[i.min(CHANGE_MIN.len() - 1)];
            save(ctx, cfg);
        }
        SettingsAction::ShowAll => super::photo_page::open(&window, ctx),
    }
}

/// Leaving the page: AirDrop ends (the Photos tab wanted it).
pub fn leave() {
    airdrop::set_wanted(false);
}

/// Takes the Photos tab's change and writes it into `config.json`.
fn save(ctx: &Ctx, cfg: wakey_core::config::BackgroundConfig) {
    ctx.background.set(cfg);
    if let Err(e) = crate::config::save_background(&cfg) {
        log::error!("settings: saving the background: {e}");
    }
    fill_photos(ctx);
}

/// The page's fixed words.
fn labels() -> SettingsLabels {
    let l = &texts::get().labels;
    SettingsLabels {
        clock: l.clock.clone(),
        tabs: [
            l.settings_display.clone(),
            l.settings_wifi.clone(),
            l.settings_photos.clone(),
            l.settings_about.clone(),
        ],
        photos_on: l.photos_on.clone(),
        photos_change: l.photos_change.clone(),
        show_all: l.show_all.clone(),
        tile_now: l.tile_now.clone(),
    }
}

/// Shows `tab`: its rows, or the Photos tab's controls (AirDrop on while
/// they show).
fn show_tab(ctx: &Ctx, tab: SettingsTab) {
    airdrop::set_wanted(tab == SettingsTab::Photos);
    if tab == SettingsTab::Photos {
        fill_photos(ctx);
    }
    let Some(source) = SOURCE.with(|s| s.borrow().clone()) else {
        return;
    };
    // The once-a-second refresh rebuilds the page only for a changed value.
    let rows = rows(&source, tab);
    if TAB.get() != tab || ROWS.with(|r| *r.borrow() != rows) {
        TAB.set(tab);
        ROWS.with(|r| r.borrow_mut().clone_from(&rows));
        pages::post(move |s: &mut UiState| {
            s.settings.tab = tab;
            s.settings.rows = rows;
        });
    }
}

/// The Photos tab's controls, count and note.
fn fill_photos(ctx: &Ctx) {
    let t = &texts::get().settings;
    let all = texts::get();
    let cfg = ctx.background.get();
    // The nearest choice to a value set in `config.json` by hand.
    let change = CHANGE_MIN
        .iter()
        .enumerate()
        .min_by_key(|(_, m)| m.abs_diff(cfg.change_min))
        .map_or(0, |(i, _)| i);
    let n = strip();
    let count = match n {
        0 => t.photos_none.clone(),
        1 => t.photos_one.clone(),
        n => fill(&t.photos_count, &[("n", &n)]),
    };
    let refused = airdrop::refused();
    // A photo of the last transfer cut short (a sound lost is the Files
    // tab's note).
    let photo_lost = airdrop::lost()
        .iter()
        .any(|n| wakey_core::airdrop::kind(n) == Some(wakey_core::airdrop::Kind::Photo));
    let failed = crate::photos::failed();
    // An arriving photo shows in the strip, not here.
    let note = match airdrop::state() {
        _ if photo_lost => t.photos_transfer_failed.clone(),
        _ if !refused.is_empty() => {
            let name = &refused[0];
            let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
            // The iPhone's hint fits only its own photo format.
            let text = if matches!(ext.as_deref(), Some("heic" | "heif")) {
                &t.photos_refused
            } else {
                &t.photos_refused_other
            };
            fill(text, &[("name", name)])
        }
        _ if failed.len() == 1 => t.photos_failed_one.clone(),
        _ if !failed.is_empty() => fill(&t.photos_failed, &[("n", &failed.len())]),
        airdrop::State::Starting => all.airdrop.starting.clone(),
        airdrop::State::Failed => all.airdrop.failed.clone(),
        airdrop::State::Ready | airdrop::State::Receiving(_) | airdrop::State::Off => {
            t.photos_airdrop.clone()
        }
    };
    let items: Vec<String> = CHANGE_MIN
        .iter()
        .map(|&m| {
            if m % 60 == 0 {
                fill(&t.hours, &[("n", &(m / 60))])
            } else {
                fill(&t.minutes, &[("n", &m)])
            }
        })
        .collect();
    pages::post(move |s: &mut UiState| {
        let p = &mut s.settings;
        p.photos_on = cfg.photos;
        p.photos_change = change;
        p.change_items = items;
        p.count = count;
        p.note = note;
    });
}

/// Thumbnails in the Photos tab's strip.
const STRIP: usize = 4;
const STRIP_W: usize = 182;
const STRIP_H: usize = 104;

/// What the strip was made for: the photos' and AirDrop's versions, the
/// photo on the clock, the conversions waiting and the photo arriving; the
/// number of photos then, and what each item's bar follows (it moves
/// without a new strip).
#[derive(Clone)]
struct StripAt {
    key: (u32, u32, Option<std::path::PathBuf>, u32, Option<String>),
    count: usize,
    live: Vec<Live>,
}

/// What a strip item's bar follows.
#[derive(Clone)]
enum Live {
    /// A thumbnail: no bar.
    Still,
    /// The photo arriving by AirDrop.
    Arriving,
    /// A photo being prepared (its name).
    Preparing(String),
}

thread_local! {
    static STRIP_AT: RefCell<Option<StripAt>> = const { RefCell::new(None) };
    /// The strip's thumbnails, freed with it.
    static STRIP_PICTURES: RefCell<Vec<PictureId>> = const { RefCell::new(Vec::new()) };
}

/// Frees the strip's thumbnails (made again when the tab shows).
pub fn drop_strip() {
    free_strip_pictures();
    pages::post(|s: &mut UiState| s.settings.strip.clear());
    STRIP_AT.with(|s| *s.borrow_mut() = None);
}

fn free_strip_pictures() {
    for id in STRIP_PICTURES.with(|p| core::mem::take(&mut *p.borrow_mut())) {
        picture::remove(id);
    }
}

/// The photo arriving by AirDrop, if it is one.
fn arriving() -> Option<wakey_core::airdrop::Progress> {
    match airdrop::state() {
        airdrop::State::Receiving(p)
            if wakey_core::airdrop::kind(&p.name) == Some(wakey_core::airdrop::Kind::Photo) =>
        {
            Some(p)
        }
        _ => None,
    }
}

/// How far a strip item's bar is, 0–1 (`None`: no bar).
fn live_progress(live: &Live) -> Option<f32> {
    let permille = match live {
        Live::Still => return None,
        Live::Arriving => arriving().map_or(0, |p| crate::photos::arrival_progress(&p)),
        Live::Preparing(name) => crate::photos::progress(name),
    };
    Some(permille as f32 / 1000.0)
}

/// The strip of the newest photos: the one arriving by AirDrop first (a
/// placeholder at once), then those ready or still being prepared (read
/// from the card only when they changed; otherwise only the bars move);
/// returns how many photos there are (also those being prepared or
/// unreadable).
fn strip() -> usize {
    use crate::photos::EntryState;
    let arriving = arriving();
    let key = (
        crate::photos::version(),
        airdrop::files_version(),
        super::background::current_picture(),
        crate::photos::pending(),
        arriving.as_ref().map(|p| p.name.clone()),
    );
    if let Some(at) = STRIP_AT.with(|s| s.borrow().clone())
        && at.key == key
    {
        let progress: Vec<Option<f32>> = at.live.iter().map(live_progress).collect();
        if progress.iter().any(Option::is_some) {
            pages::post(move |s: &mut UiState| {
                for (item, p) in s.settings.strip.iter_mut().zip(progress) {
                    if let Some(p) = p {
                        item.progress = p;
                    }
                }
            });
        }
        return at.count;
    }
    free_strip_pictures();
    let entries = crate::photos::entries();
    // As in the grid, without those that could not be read.
    let shown: Vec<&crate::photos::Entry> = entries
        .iter()
        .filter(|e| e.state != EntryState::Failed)
        .collect();
    let lives = arriving
        .iter()
        .map(|_| Live::Arriving)
        .chain(shown.iter().map(|e| match &e.state {
            EntryState::Ready(_) => Live::Still,
            _ => Live::Preparing(e.name.clone()),
        }))
        .take(STRIP);
    let pictures = arriving
        .iter()
        .map(|_| None)
        .chain(shown.iter().map(|e| match &e.state {
            EntryState::Ready(p) => Some(p),
            _ => None,
        }));
    let mut complete = true;
    let mut live = Vec::new();
    let mut now_at = None;
    let mut ids = Vec::new();
    let items: Vec<StripItem> = lives
        .zip(pictures)
        .enumerate()
        .map(|(i, (l, picture))| {
            let mut item = StripItem::default();
            match (live_progress(&l), picture) {
                (Some(progress), _) => {
                    item.preparing = true;
                    item.progress = progress;
                }
                (None, Some(p)) => {
                    if Some(p) == key.2.as_ref() {
                        now_at = Some(i);
                    }
                    match super::photo_page::thumbnail565(p, STRIP_W, STRIP_H) {
                        Ok(pic) => {
                            let id = picture::insert(pic);
                            ids.push(id);
                            item.picture = Some(id);
                        }
                        Err(_) => complete = false,
                    }
                }
                (None, None) => {}
            }
            live.push(l);
            item
        })
        .collect();
    STRIP_PICTURES.with(|p| *p.borrow_mut() = ids);
    let total = shown.len() + usize::from(arriving.is_some());
    let more = total.saturating_sub(STRIP) as u32;
    pages::post(move |s: &mut UiState| {
        s.settings.strip = items;
        s.settings.more = more;
        s.settings.now = now_at;
    });
    let count = entries.len();
    // A thumbnail missing (memory short): tried again at the next tick.
    STRIP_AT.with(|s| *s.borrow_mut() = complete.then_some(StripAt { key, count, live }));
    count
}

fn rows(page: &Source, tab: SettingsTab) -> Vec<SettingRow> {
    let t = &texts::get().settings;
    let n = |template: &str, n: &dyn Display| fill(template, &[("n", n)]);
    let row = |label: &str, value: String| SettingRow {
        label: label.into(),
        value,
    };
    let shown = &page.shown;
    match tab {
        SettingsTab::Display => vec![
            row(
                &t.sleep,
                match shown.power.sleep_when {
                    SleepWhen::Dark | SleepWhen::Unknown => &t.sleep_dark,
                    SleepWhen::Always => &t.sleep_always,
                    SleepWhen::Never => &t.sleep_never,
                }
                .clone(),
            ),
            row(&t.sleep_after, n(&t.seconds, &shown.power.sleep_after_s)),
            row(
                &t.night_pixels,
                n(&t.percent, &shown.display.night_pixels_percent),
            ),
        ],
        SettingsTab::Wifi => {
            let network = shown.ssid.clone().unwrap_or_else(|| t.not_set_up.clone());
            let mut rows = vec![row(&t.network, network)];
            let status = page.wifi.status();
            let state = match &status {
                Status::Starting => &t.starting,
                Status::NotConfigured { .. } => &t.not_set_up,
                Status::Connecting { .. } => &t.connecting,
                Status::Connected { .. } => &t.connected,
                Status::Off => &t.off,
                Status::Failed { .. } => &t.failed,
            };
            rows.push(row(&t.status, state.clone()));
            if let Status::Connected { ip, rssi, .. } = &status {
                rows.push(row(&t.ip, ip.clone()));
                if let Some(rssi) = rssi {
                    rows.push(row(&t.signal, n(&t.dbm, rssi)));
                }
            }
            rows.push(row(&t.sync, n(&t.every_hours, &shown.sync_interval_h)));
            rows
        }
        SettingsTab::Photos => Vec::new(),
        SettingsTab::About => vec![
            row(&t.version, env!("CARGO_PKG_VERSION").into()),
            row(&t.language, t.language_name.clone()),
            row(&t.time_zone, shown.time_zone.clone()),
            row(
                &t.location,
                format!(
                    "{:.2}, {:.2}",
                    shown.location.latitude, shown.location.longitude
                ),
            ),
        ],
    }
}
