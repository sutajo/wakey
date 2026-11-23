//! AirDrop: the C6 receives sound files and photos from iPhones while the
//! sound page's Files tab or the settings' Photos tab is shown
//! ([`set_wanted`]).
//!
//! The C6 runs either esp_hosted (Wi-Fi) or the AirDrop receiver: two
//! images in its two app slots ([`crate::c6`]). On the `wifi` thread,
//! [`run`] has the C6 boot the receiver (installing what is missing
//! first), then reads what it receives. The receiver makes esp_hosted the
//! next boot again, so powering the C6 off ends AirDrop.
//!
//! Received files come as frames on the C6's IO2 → GPIO14 (UART, one way;
//! `wakey_core::airdrop`) and go to `sounds/` or `images/` (by their kind)
//! as part files, renamed once the transfer is known to be whole.

use crate::board::{C6Link, sd};
use crate::c6::C6;
use crate::card_writer::{self, CardWriter};
use esp_idf_svc::hal::cpu::Core;
use esp_idf_svc::hal::gpio::AnyIOPin;
use esp_idf_svc::hal::uart::{UartRxDriver, config::Config as UartConfig};
use esp_idf_svc::hal::units::Hertz;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use wakey_core::airdrop::{Event, Frame, FrameReader, Kind, Progress, Receiver, Store};

/// The link's speed (`c6/airdrop/main/link.h`).
const BAUD: u32 = 3_000_000;
/// The UART driver's receive buffer: what arrives while a card write
/// holds this thread (at most ~300 KB/s).
const RX_BUFFER: usize = 64 * 1024;
/// A receiver that sends nothing (not even its status, once a second) for
/// this long has stopped: the C6 is powered off and on, and started again.
const SILENCE: Duration = Duration::from_secs(5);

/// What AirDrop is doing, for the sound page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Off,
    /// The C6 is being switched (or the receiver installed).
    Starting,
    /// "Wakey" is in the iPhones' AirDrop list.
    Ready,
    Receiving(Progress),
    /// It did not come up (details in the log); not again until wanted
    /// anew.
    Failed,
}

static WANTED: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<State> = Mutex::new(State::Off);
/// Bumped when a file was kept (the list reads the card again).
static FILES: AtomicU32 = AtomicU32::new(0);
/// The files of the last transfer the clock could not use (a HEIC photo).
static REFUSED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The files of the last transfer that did not arrive whole (to be sent
/// again).
static LOST: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// AirDrop on (the Files tab shows) or off. The `wifi` thread follows: a
/// Wi-Fi session under way ends first (TIDAL downloads stop and resume
/// later).
pub fn set_wanted(on: bool) {
    if WANTED.swap(on, Ordering::Relaxed) != on {
        if on {
            // A file refused or lost before is old news.
            REFUSED.lock().unwrap_or_else(|e| e.into_inner()).clear();
            LOST.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        log::info!(
            "airdrop: {}",
            if on { "wanted" } else { "no longer wanted" }
        );
    }
}

pub fn wanted() -> bool {
    WANTED.load(Ordering::Relaxed)
}

pub fn state() -> State {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Changes when received files were added to `sounds/`.
pub fn files_version() -> u32 {
    FILES.load(Ordering::Relaxed)
}

/// The files of the last transfer that were not kept for their type.
pub fn refused() -> Vec<String> {
    REFUSED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The files of the last transfer that did not arrive whole.
pub fn lost() -> Vec<String> {
    LOST.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn set_state(s: State) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

/// On the `wifi` thread, while [`wanted`]: the C6 as receiver, files to
/// the card. Returns with the C6 off.
pub(crate) fn run(link: &mut C6Link, c6: &C6) {
    set_state(State::Starting);
    let mut failures = 0;
    while wanted() {
        let result = c6.boot_receiver(&wanted).and_then(|()| receive(link));
        match result {
            Ok(()) => failures = 0,
            Err(e) => {
                log::warn!("airdrop: {e}");
                failures += 1;
                if failures >= 3 {
                    set_state(State::Failed);
                    // Not again until wanted anew.
                    while wanted() {
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            }
        }
        c6.off();
        std::thread::sleep(Duration::from_millis(300));
    }
    set_state(State::Off);
}

/// Reads the receiver's frames until AirDrop is no longer wanted. An error
/// if the receiver goes silent.
fn receive(link: &mut C6Link) -> anyhow::Result<()> {
    let config = UartConfig::new()
        .baudrate(Hertz(BAUD))
        .rx_fifo_size(RX_BUFFER);
    // SAFETY: the reborrowed UART and pin live only as long as this driver,
    // dropped before the next call reborrows them.
    let uart = UartRxDriver::new(
        unsafe { link.uart.reborrow() },
        unsafe { link.rx.reborrow() },
        Option::<AnyIOPin>::None,
        Option::<AnyIOPin>::None,
        &config,
    )?;
    let mut frames = FrameReader::new();
    let mut receiver = Receiver::new(SdStore::new());
    let mut buf = vec![0u8; 4096];
    let mut last_frame = Instant::now();
    let mut hello = false;
    let result = loop {
        if !wanted() {
            break Ok(());
        }
        let n = uart.read(&mut buf, 10).unwrap_or(0);
        for frame in frames.push(&buf[..n]) {
            last_frame = Instant::now();
            match &frame {
                Frame::Hello(v) => {
                    hello = true;
                    log::info!("airdrop: receiver {v} started");
                }
                Frame::Log(line) => log::info!("c6: {line}"),
                Frame::Done { ok, why } => log::info!(
                    "airdrop: transfer {} ({why})",
                    if *ok { "ok" } else { "failed" }
                ),
                _ => {}
            }
            match receiver.frame(frame) {
                Event::None => {}
                Event::Status { ready } => {
                    if receiver.progress().is_none() {
                        set_state(if ready { State::Ready } else { State::Starting });
                    }
                }
                Event::Progress(p) => set_state(State::Receiving(p)),
                Event::Finished {
                    kept,
                    error,
                    refused,
                    lost,
                } => {
                    if let Some(e) = &error {
                        log::warn!("airdrop: not all kept: {e}");
                    }
                    if !refused.is_empty() {
                        log::warn!("airdrop: not a type the clock uses: {refused:?}");
                    }
                    *REFUSED.lock().unwrap_or_else(|e| e.into_inner()) = refused;
                    *LOST.lock().unwrap_or_else(|e| e.into_inner()) = lost;
                    if !kept.is_empty() {
                        log::info!("airdrop: kept {kept:?}");
                        if kept
                            .iter()
                            .any(|n| wakey_core::airdrop::kind(n) == Some(Kind::Photo))
                        {
                            // Their bars go on from their arrival's; the
                            // photo list is read again before the lists
                            // hear of new files.
                            crate::photos::received(&kept);
                            crate::photos::scan();
                        }
                        FILES.fetch_add(1, Ordering::Relaxed);
                    }
                    set_state(State::Ready);
                }
            }
        }
        let silence = if hello { SILENCE } else { SILENCE * 2 };
        if last_frame.elapsed() > silence {
            break Err(anyhow::anyhow!("the receiver is silent"));
        }
    };
    receiver.abort();
    if frames.damaged() > 0 {
        log::warn!("airdrop: {} damaged frames", frames.damaged());
    }
    result
}

/// Received files on the card, sounds in `sounds/` and photos in
/// `images/`: `<name>.part` while they come.
struct SdStore {
    sounds: PathBuf,
    photos: PathBuf,
}

impl SdStore {
    fn new() -> Self {
        let sounds = sd::path(crate::sounds::DIR);
        let photos = crate::photos::dir();
        let _ = std::fs::create_dir_all(&sounds);
        let _ = std::fs::create_dir_all(&photos);
        Self { sounds, photos }
    }

    /// The folder for `name` (names come from `stored_name`: a sound or a
    /// photo).
    fn dir(&self, name: &str) -> &PathBuf {
        match wakey_core::airdrop::kind(name) {
            Some(Kind::Photo) => &self.photos,
            _ => &self.sounds,
        }
    }

    fn part(&self, name: &str) -> PathBuf {
        self.dir(name).join(format!("{name}.part"))
    }
}

/// How a received file is written: on its own thread on core 0, so the
/// UART is read on while the card is busy. Written inline (through a
/// `BufWriter` from unaligned PSRAM, ~0.3 MB/s), a stall of the card longer
/// than the 64 KiB UART buffer holds (~0.5 s at AirDrop's ~120 KB/s) lost a
/// frame, and with it the file ("gap at …"). Eight blocks hold ~2 s more,
/// and aligned whole blocks go by DMA, several times faster. On core 0: the
/// SD driver keeps its core busy while the card writes, which would starve
/// the `wifi` thread's UART reading on core 1.
const WRITER: card_writer::Options = card_writer::Options {
    blocks: 8,
    core: Core::Core0,
    priority: 2,
};

impl Store for SdStore {
    type File = CardWriter;

    fn exists(&self, name: &str) -> bool {
        self.dir(name).join(name).exists() || self.part(name).exists()
    }

    fn create(&mut self, name: &str, _size: u32) -> std::io::Result<Self::File> {
        // The blocks only from what a photo's conversion running now has
        // not been granted (its decoder allocates as it goes, and a failed
        // allocation stops the firmware).
        if !crate::photos::psram_room(card_writer::BLOCK * WRITER.blocks, 0) {
            return Err(std::io::Error::other("no memory for the write buffers now"));
        }
        CardWriter::open_with(&self.part(name), 0, WRITER)
    }

    fn write(&mut self, file: &mut Self::File, bytes: &[u8]) -> std::io::Result<()> {
        file.write(bytes)
    }

    fn close(&mut self, file: Self::File) -> std::io::Result<()> {
        // Writes the rest and syncs.
        file.finish()
    }

    fn commit(&mut self, name: &str) -> std::io::Result<()> {
        std::fs::rename(self.part(name), self.dir(name).join(name))
    }

    fn discard(&mut self, name: &str) {
        let _ = std::fs::remove_file(self.part(name));
    }
}
