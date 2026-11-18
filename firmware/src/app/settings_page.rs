//! The settings page's view model (`SettingsPage` in
//! `ui/wakey/settings_page.slint`): tabs on the left, the chosen tab's
//! settings as rows of a name and a value. Opened by the cogwheel the clock
//! page shows after a tap. The values are read-only: what `config.json`
//! says, and the Wi-Fi's state (refreshed every second while shown).

use super::screens::{AppWindow, Clock, Page, SettingRow, Settings, SettingsTab};
use super::{Ctx, show_page, texts};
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
            fill_rows(&window, &page, SettingsTab::Display);
            show_page(&window, &ctx, Page::Settings);
        }
    };
    window.global::<Clock>().on_open_settings(open);
    settings.on_back(ctx.with(|window, ctx| show_page(window, ctx, Page::Clock)));
    let weak = window.as_weak();
    let tab_page = page.clone();
    settings.on_select_tab(move |tab| {
        if let Some(window) = weak.upgrade() {
            fill_rows(&window, &tab_page, tab);
        }
    });
    let weak = window.as_weak();
    settings.on_tick(move || {
        if let Some(window) = weak.upgrade() {
            let tab = window.global::<Settings>().get_tab();
            fill_rows(&window, &page, tab);
        }
    });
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
