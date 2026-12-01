//! `config.json`: loading it, and writing the parts the clock changes
//! itself, the alarms, the photo settings and the TIDAL session (model and
//! format: [`wakey_core::config`]).
//!
//! The file is in the SD card's root. The clock also keeps a copy of it in
//! its internal flash ([`internal`]: NVS, namespace `wakey`, key `config`),
//! for when there is no card: every write goes to both, a card without the
//! file gets the copy, and without a card the clock loads and saves the
//! copy (its alarms survive a restart without a card; sounds and photos
//! still need one).
//!
//! For development the build environment can provide Wi-Fi credentials
//! when the file has none (`WAKEY_WIFI_SSID`, `WAKEY_WIFI_PASSWORD`) and
//! replace the alarms with one test alarm (`WAKEY_ALARM=HH:MM`: every day).

use crate::board::sd;
use esp_idf_svc::nvs::EspDefaultNvsPartition;
use std::io;
use std::sync::Mutex;
use wakey_core::alarm::{self, AlarmConfig};
pub use wakey_core::config::{BackgroundConfig, Config, TidalConfig, TidalSession, WifiConfig};

pub const FILE: &str = "config.json";

/// One writer at a time: alarms from the UI thread, the TIDAL session from
/// the `wifi` thread.
static WRITE: Mutex<()> = Mutex::new(());

/// Opens the internal copy (before [`load`]); without it the clock keeps
/// the file only on the card, as before.
pub fn init(nvs: EspDefaultNvsPartition) {
    if let Err(e) = internal::open(nvs) {
        log::error!("config: internal copy: {e}; without a card nothing is saved");
    }
}

/// Reads the configuration: from the card, or without one from the
/// internal copy; neither gives the defaults (first setup). A file on the
/// card that cannot be read is an error (in words, for the screen): the
/// clock must not run on defaults and overwrite it later. Settings missing
/// from the file are added to it.
pub fn load() -> Result<Config, String> {
    let mut cfg = if sd::mounted() {
        load_card()?
    } else {
        load_internal()
    };
    if cfg.wifi.is_none()
        && let Some(ssid) = option_env!("WAKEY_WIFI_SSID")
    {
        log::info!("config: Wi-Fi credentials from the build environment");
        cfg.wifi = Some(WifiConfig {
            ssid: ssid.into(),
            password: option_env!("WAKEY_WIFI_PASSWORD").unwrap_or("").into(),
        });
    }
    if let Some((h, m)) = option_env!("WAKEY_ALARM").and_then(|t| t.split_once(':'))
        && let (Ok(hour), Ok(minute)) = (h.parse(), m.parse())
    {
        log::warn!("config: test alarm {hour:02}:{minute:02} from the build environment");
        cfg.alarms = vec![AlarmConfig {
            id: 1,
            name: "Test".into(),
            hour,
            minute,
            weekdays: [1; 7],
            ..AlarmConfig::default()
        }];
        alarm::sanitize_list(&mut cfg.alarms);
    }
    Ok(cfg)
}

/// `config.json` from the card (updated there and in the internal copy).
/// A card without one gets the internal copy, if there is one: alarms set
/// up without a card stay when a card goes in.
fn load_card() -> Result<Config, String> {
    let path = sd::path(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(cfg) = recover(&path) {
                return Ok(cfg);
            }
            match internal::read() {
                Ok(Some(text)) => {
                    match sd::replace(&path, text.as_bytes()) {
                        Ok(()) => {
                            log::info!(
                                "config: no {FILE} on the card: the internal copy written to it"
                            );
                        }
                        Err(e) => log::error!("config: writing the internal copy to the card: {e}"),
                    }
                    text
                }
                Ok(None) => {
                    log::info!("config: no {FILE} ({e})");
                    return Ok(Config::default());
                }
                Err(copy) => {
                    log::error!("config: no {FILE} ({e}), and the internal copy: {copy}");
                    return Ok(Config::default());
                }
            }
        }
        Err(e) => {
            log::error!("config: {FILE}: {e}");
            return Err(e.to_string());
        }
    };
    match Config::load(&text) {
        Ok((cfg, updated)) => {
            let text = match updated {
                Some(updated) => {
                    match sd::replace(&path, updated.as_bytes()) {
                        Ok(()) => log::info!("config: updated {FILE} (new or missing settings)"),
                        Err(e) => log::error!("config: {e}"),
                    }
                    updated
                }
                None => text,
            };
            internal::follow(&text);
            Ok(cfg)
        }
        Err(e) => {
            log::error!("config: {FILE}: {e}");
            Err(e.to_string())
        }
    }
}

/// Without a card: the internal copy, or the defaults. A copy that cannot
/// be read gives the defaults (nobody can fix it by hand).
fn load_internal() -> Config {
    let text = match internal::read() {
        Ok(Some(text)) => text,
        Ok(None) => {
            log::info!("config: no card and no internal copy: the defaults");
            return Config::default();
        }
        Err(e) => {
            log::error!("config: no card, and the internal copy: {e}; the defaults");
            return Config::default();
        }
    };
    match Config::load(&text) {
        Ok((cfg, updated)) => {
            if let Some(updated) = updated
                && let Err(e) = internal::write(&updated)
            {
                log::error!("config: updating the internal copy: {e}");
            }
            log::info!("config: no card: the internal copy ({} bytes)", text.len());
            cfg
        }
        Err(e) => {
            log::error!("config: the internal copy: {e}; the defaults");
            Config::default()
        }
    }
}

/// Puts back a `config.json` that a power cut took in the middle of
/// [`sd::replace`]: between removing the old file and renaming the new one,
/// only `config.tmp` is on the card. It is used only if it parses: a power
/// cut while writing the very first file can leave it cut short, and then
/// the defaults are what the clock had anyway.
fn recover(path: &std::path::Path) -> Option<Config> {
    let tmp = path.with_extension("tmp");
    let text = std::fs::read_to_string(&tmp).ok()?;
    let cfg = match Config::load(&text) {
        Ok((cfg, _)) => cfg,
        Err(e) => {
            log::warn!("config: ignoring {}: {e}", tmp.display());
            return None;
        }
    };
    match std::fs::rename(&tmp, path) {
        Ok(()) => log::warn!("config: {FILE} recovered from {}", tmp.display()),
        Err(e) => log::error!("config: recovering {FILE} from {}: {e}", tmp.display()),
    }
    Some(cfg)
}

/// Writes `alarms` into `config.json`, keeping the rest of the file.
pub fn save_alarms(alarms: &[AlarmConfig]) -> io::Result<()> {
    let place = rewrite(|old| Config::with_alarms(old, alarms))?;
    log::info!("config: alarms saved ({place})");
    Ok(())
}

/// Writes the `background` section into `config.json`, keeping the rest
/// of the file.
pub fn save_background(background: &BackgroundConfig) -> io::Result<()> {
    let place = rewrite(|old| Config::with_background(old, background))?;
    log::info!("config: background saved ({place})");
    Ok(())
}

/// Writes the TIDAL session into `config.json` (`None`: removes it),
/// keeping the rest of the file.
pub fn save_tidal_session(session: Option<&TidalSession>) -> io::Result<()> {
    let place = rewrite(|old| Config::with_tidal_session(old, session))?;
    log::info!(
        "config: TIDAL session {} ({place})",
        if session.is_some() {
            "saved"
        } else {
            "removed"
        }
    );
    Ok(())
}

/// Replaces `config.json` with what `edit` makes of its text (`None`: no
/// file yet), on the card and in the internal copy, or without a card in
/// the internal copy only; returns where it went (for the log). A file that
/// is there but cannot be read is an error: it must not be replaced by one
/// that holds only what `edit` adds.
fn rewrite(edit: impl FnOnce(Option<&str>) -> String) -> io::Result<&'static str> {
    let _writer = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    if !sd::mounted() {
        let old = internal::read().map_err(io::Error::other)?;
        internal::write(&edit(old.as_deref()))?;
        return Ok("internal flash, no card");
    }
    let path = sd::path(FILE);
    let old = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let new = edit(old.as_deref());
    sd::replace(&path, new.as_bytes())?;
    internal::follow(&new);
    Ok("card")
}

/// `config.json`'s copy in the internal flash: a blob in NVS (namespace
/// `wakey`, key `config`), through a handle of its own. `EspNvs::set_blob`
/// erases the key before writing it, so a power cut in between would lose
/// the copy; NVS itself replaces a blob safely (the old one stays until the
/// new one is complete).
mod internal {
    use super::FILE;
    use esp_idf_svc::nvs::EspDefaultNvsPartition;
    use esp_idf_svc::sys::{self as sys, EspError, esp};
    use std::io;
    use std::sync::Mutex;

    /// The largest copy kept. The partition is 24 KB, shared with the
    /// alarms' state, and a blob being replaced takes its old and its new
    /// size until the new one is complete.
    const MAX: usize = 8 * 1024;

    struct Store {
        handle: sys::nvs_handle_t,
        /// Keeps NVS initialised while the handle is open.
        _partition: EspDefaultNvsPartition,
    }

    static STORE: Mutex<Option<Store>> = Mutex::new(None);

    pub fn open(partition: EspDefaultNvsPartition) -> Result<(), EspError> {
        let mut handle: sys::nvs_handle_t = 0;
        // SAFETY: plain calls with pointers that live for them.
        unsafe {
            esp!(sys::nvs_open(
                c"wakey".as_ptr(),
                sys::nvs_open_mode_t_NVS_READWRITE,
                &mut handle
            ))?;
            let mut stats: sys::nvs_stats_t = core::mem::zeroed();
            if sys::nvs_get_stats(core::ptr::null(), &mut stats) == sys::ESP_OK {
                log::info!(
                    "config: internal flash (NVS): {} of {} entries used",
                    stats.used_entries,
                    stats.total_entries
                );
            }
        }
        *STORE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Store {
            handle,
            _partition: partition,
        });
        Ok(())
    }

    /// The copy, if there is one.
    pub fn read() -> Result<Option<String>, String> {
        let store = STORE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = store.as_ref() else {
            return Ok(None);
        };
        let mut len = 0usize;
        // SAFETY: a null buffer asks for the length only.
        let err = unsafe {
            sys::nvs_get_blob(
                store.handle,
                c"config".as_ptr(),
                core::ptr::null_mut(),
                &mut len,
            )
        };
        if err == sys::ESP_ERR_NVS_NOT_FOUND {
            return Ok(None);
        }
        esp!(err).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; len];
        // SAFETY: the buffer holds `len` bytes.
        esp!(unsafe {
            sys::nvs_get_blob(
                store.handle,
                c"config".as_ptr(),
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        })
        .map_err(|e| e.to_string())?;
        buf.truncate(len);
        String::from_utf8(buf)
            .map(Some)
            .map_err(|e| format!("not text: {e}"))
    }

    /// Replaces the copy with `text`.
    pub fn write(text: &str) -> io::Result<()> {
        if text.len() > MAX {
            return Err(io::Error::other(format!(
                "{FILE} is {} bytes, more than the internal flash keeps ({MAX})",
                text.len()
            )));
        }
        let store = STORE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(store) = store.as_ref() else {
            return Err(io::Error::other("no internal flash"));
        };
        // SAFETY: `text` lives for the call.
        unsafe {
            esp!(sys::nvs_set_blob(
                store.handle,
                c"config".as_ptr(),
                text.as_ptr().cast(),
                text.len()
            ))
            .and_then(|()| esp!(sys::nvs_commit(store.handle)))
        }
        .map_err(|e| io::Error::other(format!("internal flash: {e}")))
    }

    /// Makes the copy what the card holds (written only when it differs).
    pub fn follow(text: &str) {
        if read().ok().flatten().as_deref() == Some(text) {
            return;
        }
        match write(text) {
            Ok(()) => log::info!("config: internal copy updated ({} bytes)", text.len()),
            Err(e) => log::warn!("config: internal copy not updated: {e}"),
        }
    }
}
