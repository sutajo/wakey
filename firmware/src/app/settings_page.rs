//! The settings page's view model (`SettingsPage` in
//! `ui/wakey/settings_page.slint`): tabs on the left, the chosen tab's
//! settings as rows of a name and a value. Opened by the cogwheel the clock
//! page shows after a tap. The values are read-only: what `config.json`
//! says, and the Wi-Fi's state (refreshed every second while shown).
//!
//! The Photos tab sets the clock face's background (`app::background`):
//! photos on or off and how often they change (saved in `config.json`),
//! and the first photos as a strip that opens the photo grid
//! (`app::photo_page`), those still being prepared with how far they are.
//! While it is shown, AirDrop takes photos.

use super::background::CHANGE_MIN;
use super::screens::{AppWindow, Clock, Page, PhotoStripItem, SettingRow, Settings, SettingsTab};
use super::{Ctx, show_page, texts};
use crate::airdrop;
use crate::net::{Status, Wifi};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::fmt::Display;
use std::rc::Rc;
use wakey_core::config::{Config, DisplayConfig, PowerConfig, SleepWhen};
use wakey_core::lang::fill;
use wakey_core::sky::Location;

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

/// Connects the page's callbacks and the clock page's cogwheel.
pub fn start(window: &AppWindow, ctx: &Rc<Ctx>, shown: Shown, wifi: Wifi) {
    let page = Rc::new(Source { shown, wifi });
    let settings = window.global::<Settings>();

    let open = {
        let (ctx, page) = (ctx.clone(), page.clone());
        move || {
            let Some(window) = ctx.window.upgrade() else {
                return;
            };
            // Opens on the first tab, as the alarm list opens at its top.
            show_tab(&window, &ctx, &page, SettingsTab::Display);
            show_page(&window, &ctx, Page::Settings);
        }
    };
    window.global::<Clock>().on_open_settings(open);
    settings.on_back(ctx.with(|window, ctx| show_page(window, ctx, Page::Clock)));
    let (tab_ctx, tab_page) = (ctx.clone(), page.clone());
    settings.on_select_tab(move |tab| {
        if let Some(window) = tab_ctx.window.upgrade() {
            show_tab(&window, &tab_ctx, &tab_page, tab);
        }
    });
    let tick_ctx = ctx.clone();
    settings.on_tick(move || {
        if let Some(window) = tick_ctx.window.upgrade() {
            let tab = window.global::<Settings>().get_tab();
            show_tab(&window, &tick_ctx, &page, tab);
        }
    });
    settings.on_photos_toggled(ctx.with_arg(|window, ctx, on: bool| {
        let mut cfg = ctx.background.get();
        cfg.photos = on;
        save(window, ctx, cfg);
    }));
    settings.on_photos_change_chosen(ctx.with_arg(|window, ctx, i: i32| {
        let mut cfg = ctx.background.get();
        cfg.change_min = CHANGE_MIN[(i.max(0) as usize).min(CHANGE_MIN.len() - 1)];
        save(window, ctx, cfg);
    }));
    settings.on_photos_show_all(ctx.with(super::photo_page::open));
}

/// Leaving the page: AirDrop ends (the Photos tab wanted it).
pub fn leave() {
    airdrop::set_wanted(false);
}

/// Takes the Photos tab's change and writes it into `config.json`.
fn save(window: &AppWindow, ctx: &Ctx, cfg: wakey_core::config::BackgroundConfig) {
    ctx.background.set(cfg);
    if let Err(e) = crate::config::save_background(&cfg) {
        log::error!("settings: saving the background: {e}");
    }
    fill_photos(window, ctx);
}

/// Shows `tab`: its rows, or the Photos tab's controls (AirDrop on while
/// they show).
fn show_tab(window: &AppWindow, ctx: &Ctx, page: &Source, tab: SettingsTab) {
    airdrop::set_wanted(tab == SettingsTab::Photos);
    if tab == SettingsTab::Photos {
        fill_photos(window, ctx);
    }
    fill_rows(window, page, tab);
}

/// The Photos tab's controls, count and note.
fn fill_photos(window: &AppWindow, ctx: &Ctx) {
    let t = &texts::get().settings;
    let all = texts::get();
    let s = window.global::<Settings>();
    let cfg = ctx.background.get();
    // The nearest choice to a value set in `config.json` by hand.
    let change = CHANGE_MIN
        .iter()
        .enumerate()
        .min_by_key(|(_, m)| m.abs_diff(cfg.change_min))
        .map_or(0, |(i, _)| i as i32);
    let n = strip(window);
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
    if s.get_photos_change_items().row_count() == 0 {
        let items: Vec<slint::SharedString> = CHANGE_MIN
            .iter()
            .map(|&m| {
                if m % 60 == 0 {
                    fill(&t.hours, &[("n", &(m / 60))])
                } else {
                    fill(&t.minutes, &[("n", &m)])
                }
                .into()
            })
            .collect();
        s.set_photos_change_items(ModelRc::new(VecModel::from(items)));
    }
    if s.get_photos_on() != cfg.photos {
        s.set_photos_on(cfg.photos);
    }
    if s.get_photos_change() != change {
        s.set_photos_change(change);
    }
    if s.get_photos_count().as_str() != count {
        s.set_photos_count(count.into());
    }
    if s.get_photos_note().as_str() != note {
        s.set_photos_note(note.into());
    }
}

/// Thumbnails in the Photos tab's strip.
const STRIP: usize = 4;
const STRIP_W: usize = 182;
const STRIP_H: usize = 102;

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
    static STRIP_AT: std::cell::RefCell<Option<StripAt>> = const { std::cell::RefCell::new(None) };
}

/// Frees the strip's thumbnails (made again when the tab shows).
pub fn drop_strip(window: &AppWindow) {
    window
        .global::<Settings>()
        .set_photos_strip(ModelRc::new(VecModel::from(Vec::<PhotoStripItem>::new())));
    STRIP_AT.with(|s| *s.borrow_mut() = None);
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
fn strip(window: &AppWindow) -> usize {
    use crate::photos::EntryState;
    let s = window.global::<Settings>();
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
        let model = s.get_photos_strip();
        for (i, live) in at.live.iter().enumerate() {
            if let (Some(progress), Some(mut item)) = (live_progress(live), model.row_data(i))
                && item.progress != progress
            {
                item.progress = progress;
                model.set_row_data(i, item);
            }
        }
        return at.count;
    }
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
    let mut now_at = -1;
    let items: Vec<PhotoStripItem> = lives
        .zip(pictures)
        .enumerate()
        .map(|(i, (l, picture))| {
            let mut item = PhotoStripItem {
                image: slint::Image::default(),
                preparing: false,
                progress: 0.0,
            };
            match (live_progress(&l), picture) {
                (Some(progress), _) => {
                    item.preparing = true;
                    item.progress = progress;
                }
                (None, Some(p)) => {
                    if Some(p) == key.2.as_ref() {
                        now_at = i as i32;
                    }
                    item.image =
                        super::photo_page::thumbnail(p, STRIP_W, STRIP_H).unwrap_or_else(|_| {
                            complete = false;
                            slint::Image::default()
                        });
                }
                (None, None) => {}
            }
            live.push(l);
            item
        })
        .collect();
    let total = shown.len() + usize::from(arriving.is_some());
    s.set_photos_strip(ModelRc::new(VecModel::from(items)));
    s.set_photos_more(total.saturating_sub(STRIP) as i32);
    s.set_photos_now(now_at);
    let count = entries.len();
    // A thumbnail missing (memory short): tried again at the next tick.
    STRIP_AT.with(|s| *s.borrow_mut() = complete.then_some(StripAt { key, count, live }));
    count
}

/// What the rows are made from.
struct Source {
    shown: Shown,
    wifi: Wifi,
}

/// Shows `tab` and its rows; rows that did not change are not set again
/// (the once-a-second refresh repaints only a changed value).
fn fill_rows(window: &AppWindow, page: &Source, tab: SettingsTab) {
    let rows = rows(page, tab);
    let settings = window.global::<Settings>();
    let current = settings.get_rows();
    if settings.get_tab() == tab
        && let Some(model) = current.as_any().downcast_ref::<VecModel<SettingRow>>()
        && model.row_count() == rows.len()
    {
        for (i, row) in rows.into_iter().enumerate() {
            if model.row_data(i).as_ref() != Some(&row) {
                model.set_row_data(i, row);
            }
        }
        return;
    }
    settings.set_tab(tab);
    settings.set_rows(ModelRc::new(VecModel::from(rows)));
}

fn rows(page: &Source, tab: SettingsTab) -> Vec<SettingRow> {
    let t = &texts::get().settings;
    let n = |template: &str, n: &dyn Display| fill(template, &[("n", n)]);
    let row = |label: &str, value: String| SettingRow {
        label: label.into(),
        value: value.into(),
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
