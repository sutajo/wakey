//! A picture behind the UI: the clock face's photo. Each line Slint
//! renders starts as the picture's line ([`fill`], from the line
//! providers), and Slint draws over it; a window whose background is
//! transparent leaves the line as it is (a patch in the vendored renderer).
//!
//! The pictures need memory the app does not have to spare (1.8 MB each,
//! two for a crossfade; ~1.9 MB of PSRAM is free). They borrow the list
//! layer's row ring instead, which only the alarm list and the sound page
//! use: while the app wants a picture ([`set_wanted`]) and neither list is
//! shown, `list_layer::SharedLayers` lends the ring here ([`lend`]) and
//! takes it back when a list's page opens ([`reclaim`]; the list renders
//! its rows again). The pictures are then gone and are loaded again: on the
//! way back to the clock the app takes the ring at once and loads the photo
//! before the slide starts ([`take_now`], [`load_now`]), so the clock comes
//! in with it.
//!
//! Loading reads a converted picture (`crate::photos`) into a slot in
//! pieces, in the render loop's idle time ([`idle_work`]), turned upright
//! on the way. All of this is on the UI thread.

use crate::display::cache;
use std::cell::RefCell;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use wakey_core::photo::{self, HEIGHT, Header, WIDTH};

/// Pixels of a slot: one screen.
const SLOT_PX: usize = WIDTH * HEIGHT;
/// Two slots: the picture shown and the next (or the one faded from).
const SLOTS: usize = 2;
/// Pixels of the two slots.
pub const PIXELS: usize = SLOTS * SLOT_PX;
/// Pixels the ring must have: the slots, then the staging area a picture
/// to turn is read into ([`CHUNK`] bytes; the ring has room to spare, so
/// nothing is allocated for it).
const RING_PIXELS: usize = PIXELS + CHUNK / 2;
/// Bytes read at a time: into a buffer for a picture to turn, straight
/// into the slot for one stored upright.
const CHUNK: usize = 32 * 1024;
const DIRECT_CHUNK: usize = 128 * 1024;
/// Loading per piece of idle work, at most (a touch waits no longer). Each
/// piece also costs a panel frame of the render loop: in 32 KiB pieces a
/// picture took 1.4 s.
const BUDGET: Duration = Duration::from_millis(12);

/// A picture being read into a slot.
struct Load {
    slot: usize,
    path: PathBuf,
    file: File,
    header: Header,
    /// Stored pixels placed so far.
    done: usize,
    /// When loading started, and the time spent reading the card.
    started: Instant,
    reading: Duration,
    /// A picture to turn: read through the ring's staging area (DMA-capable
    /// and cache-line aligned, so the card reads into it directly; a `Vec`
    /// goes through a bounce buffer a sector at a time: 2.2 MB/s).
    turned: bool,
}

#[derive(Default)]
struct State {
    wanted: bool,
    /// The lent ring: `PIXELS` pixels.
    mem: Option<*mut u16>,
    /// The picture each slot holds, once whole.
    held: [Option<PathBuf>; SLOTS],
    load: Option<Load>,
    /// The slot shown, and the one it fades in over (with `mix` of 256).
    shown: Option<usize>,
    from: Option<usize>,
    mix: u32,
    /// Pictures that could not be read: not tried again (until
    /// [`forget_failures`]).
    failed: Vec<PathBuf>,
    /// The list layer's ring (registered once).
    ring: Option<(*mut u16, usize)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// The app wants a picture shown (the clock page with its photos on): the
/// ring is lent when no list needs it.
pub fn set_wanted(on: bool) {
    with(|s| s.wanted = on);
}

pub(super) fn wanted() -> bool {
    with(|s| s.wanted)
}

/// The ring is here: pictures can be loaded.
pub fn lent() -> bool {
    with(|s| s.mem.is_some())
}

/// The list layer's ring (`pixels` ≥ [`PIXELS`]), for [`take_now`].
pub(super) fn register_ring(buf: *mut u16, pixels: usize) {
    assert!(
        pixels >= RING_PIXELS,
        "list ring too small for the backdrop"
    );
    with(|s| s.ring = Some((buf, pixels)));
}

/// The list layer lends its ring (`pixels` ≥ [`PIXELS`]).
pub(super) fn lend(buf: *mut u16, pixels: usize) {
    assert!(
        pixels >= RING_PIXELS,
        "list ring too small for the backdrop"
    );
    with(|s| lend_to(s, buf));
}

fn lend_to(s: &mut State, buf: *mut u16) {
    // SAFETY: the ring is the list layer's PSRAM, which no DMA engine
    // touches while it is lent; cached copies of what the DMA wrote there
    // must not be taken for ours.
    unsafe { cache::invalidate(buf, RING_PIXELS) };
    s.mem = Some(buf);
    log::info!("backdrop: list ring lent");
}

/// Takes the ring now, before the clock page is shown again: from the UI
/// thread between frames, when the list layer's copies are done. A list
/// still moving just stops: its page is gone, and the layer ends the
/// scroll at its next turn without drawing (`stop_composing` only hands
/// the position to the page), then sees the ring lent. True if the ring is
/// here.
pub fn take_now() -> bool {
    with(|s| {
        if s.mem.is_none()
            && let Some((buf, _)) = s.ring
        {
            lend_to(s, buf);
        }
        s.mem.is_some()
    })
}

/// Loads `path` now, all of it (~0.2 s): for a page change that should
/// show it at once. True if it is loaded.
pub fn load_now(path: &Path) -> bool {
    if prepare(path) {
        return true;
    }
    while load_chunk() {}
    prepare(path)
}

/// The list layer takes its ring back: the pictures are gone.
pub(super) fn reclaim() {
    with(|s| {
        if let Some(buf) = s.mem.take() {
            // SAFETY: as in `lend`; the DMA engines read PSRAM, not the
            // cache, so what the CPU wrote goes there first (stale lines
            // written back later would spoil the list's rows).
            unsafe { cache::writeback(buf, RING_PIXELS) };
        }
        *s = State {
            wanted: s.wanted,
            failed: core::mem::take(&mut s.failed),
            ring: s.ring,
            ..State::default()
        };
    });
    log::info!("backdrop: list ring taken back");
}

/// True if `path` is loaded (ready for [`show`]); otherwise starts loading
/// it into a slot that is neither shown nor faded from, if there is one.
pub fn prepare(path: &Path) -> bool {
    with(|s| {
        if s.mem.is_none() {
            return false;
        }
        if s.held.iter().any(|h| h.as_deref() == Some(path)) {
            return true;
        }
        if s.load.as_ref().is_some_and(|l| l.path == path) || s.failed.iter().any(|f| f == path) {
            return false;
        }
        let Some(slot) = (0..SLOTS).find(|&i| Some(i) != s.shown && Some(i) != s.from) else {
            return false;
        };
        s.held[slot] = None;
        s.load = None;
        let opened = File::open(path).ok().and_then(|mut file| {
            let header = crate::photos::read_header(&mut file)?;
            Some((file, header))
        });
        match opened {
            Some((file, header)) => {
                s.load = Some(Load {
                    slot,
                    path: path.to_owned(),
                    file,
                    header,
                    done: 0,
                    started: Instant::now(),
                    reading: Duration::ZERO,
                    turned: header.orientation != 1,
                });
            }
            None => {
                log::warn!("backdrop: {} cannot be read", path.display());
                s.failed.push(path.to_owned());
            }
        }
        false
    })
}

/// The pictures changed (converted again): those that could not be read
/// are tried again.
pub fn forget_failures() {
    with(|s| s.failed.clear());
}

/// Shows the loaded `path`, over the picture shown so far (faded by
/// [`set_mix`]). False if it is not loaded.
pub fn show(path: &Path) -> bool {
    with(|s| {
        let Some(slot) = s.held.iter().position(|h| h.as_deref() == Some(path)) else {
            return false;
        };
        s.from = s.shown.filter(|&f| f != slot);
        s.shown = Some(slot);
        s.mix = if s.from.is_some() { 0 } else { 256 };
        true
    })
}

/// How far the shown picture has faded in over the previous one (0–1).
pub fn set_mix(t: f32) {
    with(|s| {
        s.mix = (t.clamp(0.0, 1.0) * 256.0) as u32;
        if s.mix >= 256 {
            s.from = None;
        }
    });
}

/// The picture shown, if any.
pub fn shown() -> Option<PathBuf> {
    with(|s| s.shown.and_then(|i| s.held[i].clone()))
}

/// Nothing shown any more (the slots stay loaded).
pub fn hide() {
    with(|s| {
        s.shown = None;
        s.from = None;
    });
}

/// One piece of loading, in the render loop's idle time; false if there
/// was nothing to do.
pub(super) fn idle_work() -> bool {
    let start = Instant::now();
    let mut worked = false;
    while load_chunk() {
        worked = true;
        if start.elapsed() >= BUDGET {
            break;
        }
    }
    worked
}

/// Reads and places one chunk; false if nothing is loading.
fn load_chunk() -> bool {
    with(|s| {
        let (Some(mem), Some(load)) = (s.mem, s.load.as_mut()) else {
            return false;
        };
        let (w, h) = (
            usize::from(load.header.width),
            usize::from(load.header.height),
        );
        // SAFETY: the lent ring holds `PIXELS` pixels; the slot is one
        // screen of them, written only here.
        let slot = unsafe { mem.add(load.slot * SLOT_PX) };
        let t = Instant::now();
        // The SDMMC driver keeps the cache in step with its DMA (written
        // back before, invalidated after): no maintenance here.
        let read = match load.turned {
            // Upright: the file's rows are the slot's, read in by DMA.
            false => {
                let n = (DIRECT_CHUNK / 2).min(w * h - load.done);
                // SAFETY: `n` pixels of the slot from `done`, only written
                // here.
                let bytes = unsafe {
                    core::slice::from_raw_parts_mut(slot.add(load.done).cast::<u8>(), n * 2)
                };
                load.file.read_exact(bytes).map(|()| n)
            }
            true => {
                let n = (CHUNK / 2).min(w * h - load.done);
                // SAFETY: the staging area after the slots (`RING_PIXELS`),
                // only used here.
                let bytes =
                    unsafe { core::slice::from_raw_parts_mut(mem.add(PIXELS).cast::<u8>(), n * 2) };
                load.file.read_exact(bytes).map(|()| {
                    let o = load.header.orientation;
                    for (k, px) in bytes.as_chunks::<2>().0.iter().enumerate() {
                        let i = load.done + k;
                        let (x, y) = photo::upright(o, w, h, i % w, i / w);
                        // SAFETY: (x, y) is on the screen (`upright`).
                        unsafe { *slot.add(y * WIDTH + x) = u16::from_le_bytes(*px) };
                    }
                    n
                })
            }
        };
        load.reading += t.elapsed();
        match read {
            Ok(n) => load.done += n,
            Err(e) => {
                log::warn!("backdrop: {}: {e}", load.path.display());
                if let Some(load) = s.load.take() {
                    s.failed.push(load.path);
                }
                return true;
            }
        }
        if load.done == w * h {
            let load = s.load.take().expect("loading");
            log::info!(
                "backdrop: {} loaded in {} ms ({} ms reading)",
                load.path.display(),
                load.started.elapsed().as_millis(),
                load.reading.as_millis()
            );
            s.held[load.slot] = Some(load.path);
        }
        true
    })
}

/// Starts landscape line `line` (pixels `range`) with the picture shown;
/// leaves it alone when nothing is.
pub(super) fn fill(line: usize, range: core::ops::Range<usize>, px: &mut [u16]) {
    with(|s| {
        let (Some(mem), Some(shown)) = (s.mem, s.shown) else {
            return;
        };
        if line >= HEIGHT || range.end > WIDTH {
            return;
        }
        let at = |slot: usize| {
            // SAFETY: within the lent ring (slot < SLOTS, line < HEIGHT,
            // range within WIDTH).
            unsafe {
                core::slice::from_raw_parts(
                    mem.add(slot * SLOT_PX + line * WIDTH + range.start),
                    range.len(),
                )
            }
        };
        let new = at(shown);
        match s.from {
            Some(from) if s.mix < 256 => {
                let (m, n) = (s.mix, 256 - s.mix);
                for ((out, &a), &b) in px.iter_mut().zip(at(from)).zip(new) {
                    *out = blend(a, b, n, m);
                }
            }
            _ => px.copy_from_slice(new),
        }
    });
}

/// `a` × `n` + `b` × `m` (n + m = 256), per RGB565 channel.
fn blend(a: u16, b: u16, n: u32, m: u32) -> u16 {
    let (a, b) = (u32::from(a), u32::from(b));
    let ch =
        |shift: u32, mask: u32| (((a >> shift & mask) * n + (b >> shift & mask) * m) >> 8) << shift;
    (ch(11, 0x1f) | ch(5, 0x3f) | ch(0, 0x1f)) as u16
}
