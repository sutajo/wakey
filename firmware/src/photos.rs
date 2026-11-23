//! Photos for the clock face's background: JPEGs in `images/` on the card
//! (received by AirDrop, or copied there), each converted once into a
//! screen-sized picture in `images/.wakey/` ([`wakey_core::photo`]), which
//! the clock face shows ([`crate::ui::backdrop`]).
//!
//! The work runs on threads of their own (core 1, priority 1, below the
//! audio decoder): `photos` waits for [`scan`] (at start, and when AirDrop
//! kept a photo) and [`delete`], and each scan runs on `photo-convert`, a
//! thread with the decoder's large stack that ends with the scan. A scan
//! converts the photos that have no picture yet, newest first, and deletes
//! pictures whose photo is gone. A 12 MP photo takes ~3 s and
//! ~200 KiB of PSRAM (10.5 s and 433 KiB before decoding only the crop at
//! half size, writing by DMA beside the decoding and reading through
//! zune's reader trait directly). It is bound by the SD card: reading the
//! photo and writing the 1.8 MB picture share its bus, and this card
//! writes at 0.7–1.4 MB/s; the decoding (~1.1 s) and averaging (~1 s) run
//! while it writes. Each conversion logs where its time went.

use crate::board::sd;
use crate::psram::PsramBuffer;
use crate::runtime::Thread;
use esp_idf_svc::hal::cpu::Core;
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wakey_core::photo::{self, HEADER_BYTES, Header, ZByteIoError, ZByteReaderTrait, ZSeekFrom};

/// The photos, on the card.
pub const DIR: &str = "images";
/// Their converted pictures (hidden in Finder: the dot).
const PICTURES: &str = "images/.wakey";
const PICTURE_EXT: &str = "wbg";

enum Command {
    Scan,
    /// These photos (names in `images/`) and their pictures.
    Delete(Vec<String>),
}

static COMMANDS: OnceLock<Mutex<Sender<Command>>> = OnceLock::new();
/// Bumped when the pictures changed (one converted, deleted).
static VERSION: AtomicU32 = AtomicU32::new(0);
/// Photos waiting for their conversion.
static PENDING: AtomicU32 = AtomicU32::new(0);
/// Photos that could not be converted since start (not tried again until
/// the next start).
static FAILED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The photo being converted now (its name in `images/`).
static CONVERTING: Mutex<Option<String>> = Mutex::new(None);
/// How far its picture is written, per mille.
static PROGRESS: AtomicU32 = AtomicU32::new(0);
/// Time the conversion running now has spent reading the photo from the
/// card and writing its picture (µs): the rest is decoding and shrinking.
static READ_US: AtomicU32 = AtomicU32::new(0);
static WRITE_US: AtomicU32 = AtomicU32::new(0);

/// Adds the time since `t` to `total` (µs).
fn add_time(total: &AtomicU32, t: Instant) {
    total.fetch_add(t.elapsed().as_micros() as u32, Ordering::Relaxed);
}

/// Starts the `photos` thread and its first scan.
pub fn start() {
    *THUMB_BUF.lock().unwrap_or_else(|e| e.into_inner()) =
        PsramBuffer::new(photo::THUMB_BYTES, esp_idf_svc::sys::MALLOC_CAP_DMA);
    let (tx, rx) = channel();
    if COMMANDS.set(Mutex::new(tx)).is_err() {
        log::error!("photos: started twice");
        return;
    }
    // Waits for commands and deletes: a small stack. The conversions run
    // on a thread of their own while there is work ([`on_big_stack`]).
    let spawned = Thread::new(c"photos", 12 * 1024)
        .core(Core::Core1)
        .priority(1)
        .stack_in_psram()
        .spawn(move || run(rx));
    if let Err(e) = spawned {
        log::error!("photos: thread not started: {e}");
        return;
    }
    scan();
}

fn send(command: Command) {
    if let Some(tx) = COMMANDS.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(command);
    }
}

/// Converts what is new in `images/` (the `photos` thread runs it on
/// `photo-convert`).
pub fn scan() {
    // New files may be there: the list is read again (now, for the lists
    // asking before the scan runs).
    forget_photos();
    send(Command::Scan);
}

/// Deletes these photos (names in `images/`) and their pictures (on the
/// `photos` thread).
pub fn delete(names: Vec<String>) {
    // Gone for everyone at once: the thread may be busy converting for a
    // while before it gets to the files.
    lock(&DELETING).extend(names.iter().cloned());
    VERSION.fetch_add(1, Ordering::Relaxed);
    send(Command::Delete(names));
}

/// Photos asked to be deleted whose files may still be there: left out of
/// every list, and not converted.
static DELETING: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// True if photo `name` is being deleted.
fn deleting(name: &str) -> bool {
    lock(&DELETING).iter().any(|d| d == name)
}

/// A photo in `images/` and how far it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its name in `images/`.
    pub name: String,
    pub state: EntryState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryState {
    /// Converted: its picture (with the thumbnail).
    Ready(PathBuf),
    /// Waiting for (or in) its conversion.
    Preparing,
    /// Could not be converted.
    Failed,
}

/// Every photo in `images/`, by name, with its state.
pub fn entries() -> Vec<Entry> {
    let failed = failed();
    photos()
        .into_iter()
        .filter(|n| !deleting(n))
        .map(|name| {
            let picture = picture_path(&name);
            let ready = File::open(&picture)
                .ok()
                .and_then(|mut f| read_header(&mut f))
                .is_some();
            let state = if ready {
                EntryState::Ready(picture)
            } else if failed.contains(&name) {
                EntryState::Failed
            } else {
                EntryState::Preparing
            };
            Entry { name, state }
        })
        .collect()
}

/// The buffer thumbnails are read into: allocated once, at start, while
/// PSRAM is still in one piece (later the largest free block can be as
/// small as 160 KiB).
static THUMB_BUF: Mutex<Option<PsramBuffer>> = Mutex::new(None);

/// A picture's thumbnail, handed to `f` with the picture's header (the
/// orientation): the pixels as stored (RGB565 little-endian,
/// [`photo::thumb_size`]). Read by DMA into aligned PSRAM (the thumbnail
/// starts on a card sector): ~10 ms.
pub fn with_thumbnail<T>(
    picture: &std::path::Path,
    f: impl FnOnce(&Header, &[u8]) -> T,
) -> Option<T> {
    use std::io::{Seek, SeekFrom};
    let mut file = File::open(picture).ok()?;
    let header = read_header(&mut file)?;
    file.seek(SeekFrom::Start((HEADER_BYTES + photo::PIXEL_BYTES) as u64))
        .ok()?;
    let guard = THUMB_BUF.lock().unwrap_or_else(|e| e.into_inner());
    let buf = guard.as_ref()?;
    // SAFETY: the buffer's THUMB_BYTES bytes, only used here (the lock).
    let bytes = unsafe { core::slice::from_raw_parts_mut(buf.as_mut_ptr(), photo::THUMB_BYTES) };
    // ESP-IDF's SDMMC driver keeps the cache in step with its DMA (written
    // back before, invalidated after); a part sector comes by the CPU
    // through FatFs's buffer. Invalidating here would drop those bytes.
    file.read_exact(bytes).ok()?;
    Some(f(&header, bytes))
}

/// True if `bytes` more can be taken from PSRAM now and `margin` stays
/// free. A failed allocation stops the firmware, so whatever is large asks
/// first (a photo's conversion can hold ~0.4 MB for a while).
pub fn psram_room(bytes: usize, margin: usize) -> bool {
    use esp_idf_svc::sys::{self, MALLOC_CAP_SPIRAM};
    // SAFETY: plain queries of the heap allocator.
    let (free, block) = unsafe {
        (
            sys::heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
            sys::heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM),
        )
    };
    let reserved = RESERVED.load(Ordering::Relaxed);
    free >= bytes + margin + reserved && block >= bytes
}

/// Memory a running conversion has been granted but may not have taken
/// yet (the decoder allocates as it goes): the UI's checks leave it free.
static RESERVED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Reads a file for the JPEG decoder: a 64 KiB buffer the card fills by
/// DMA (cache-line aligned PSRAM, sector-aligned file positions), and a
/// seek within the buffer only moves in it. The decoder peeks by reading
/// and seeking back; `BufReader` drops its buffer on every seek and read
/// the card again each time (a 12 MP photo took minutes).
struct CardReader {
    file: File,
    buf: PsramBuffer,
    cap: usize,
    /// File position of `buf[0]`; the file itself is at `start + len`.
    start: u64,
    len: usize,
    pos: usize,
}

/// The read buffer's size, and the picture writer's block size. Measured
/// with a 12 MP photo (`photo-bench`): smaller reads wait longer behind the
/// writes on the shared SD bus (8 KiB: +0.3–0.7 s), and with the writes
/// beside the decoding the block size hardly counts (2 × 8 KiB to 2 × 64
/// KiB alike); the card's own speed varies more than either. 8 KiB each
/// would save ~100 KiB for ~15 % more time.
const READ_BYTES: usize = 64 * 1024;
const BLOCK_BYTES: usize = 32 * 1024;

impl CardReader {
    fn new(file: File) -> io::Result<Self> {
        let cap = READ_BYTES;
        let buf = PsramBuffer::new(cap, esp_idf_svc::sys::MALLOC_CAP_DMA)
            .ok_or_else(|| io::Error::other("no PSRAM for the reader"))?;
        Ok(Self {
            file,
            buf,
            cap,
            start: 0,
            len: 0,
            pos: 0,
        })
    }

    fn buffered(&self) -> &[u8] {
        // SAFETY: the buffer's first `len` bytes, written by `refill`.
        unsafe { core::slice::from_raw_parts(self.buf.as_mut_ptr(), self.len) }
    }

    /// The next piece of the file after the buffer (`pos` past its end).
    fn refill(&mut self) -> io::Result<()> {
        self.start += self.len as u64;
        self.pos -= self.len;
        self.len = 0;
        let t = Instant::now();
        // SAFETY: the buffer's `cap` bytes, only used here.
        let all = unsafe { core::slice::from_raw_parts_mut(self.buf.as_mut_ptr(), self.cap) };
        while self.len < self.cap {
            match self.file.read(&mut all[self.len..]) {
                Ok(0) => break,
                Ok(n) => self.len += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        // No cache maintenance here: the SDMMC driver does it for its DMA,
        // and a part sector is copied by the CPU (see `with_thumbnail`).
        add_time(&READ_US, t);
        Ok(())
    }
}

impl CardReader {
    /// Buffered bytes from `pos` on, refilled when used up (empty at the
    /// end of the file).
    #[inline(always)]
    fn ahead(&mut self) -> io::Result<&[u8]> {
        if self.pos >= self.len {
            self.refill()?;
        }
        let (pos, len) = (self.pos.min(self.len), self.len);
        Ok(&self.buffered()[pos..len])
    }

    fn seek_to(&mut self, to: ZSeekFrom) -> io::Result<u64> {
        let here = self.start + self.pos as u64;
        let target = match to {
            ZSeekFrom::Start(n) => n,
            ZSeekFrom::Current(d) => here
                .checked_add_signed(d)
                .ok_or_else(|| io::Error::other("seek before the start"))?,
            ZSeekFrom::End(d) => self
                .file
                .metadata()?
                .len()
                .checked_add_signed(d)
                .ok_or_else(|| io::Error::other("seek before the start"))?,
        };
        if target >= self.start && target <= self.start + self.len as u64 {
            self.pos = (target - self.start) as usize;
        } else {
            // From the sector it is in, so the card reads stay aligned.
            self.start = target & !511;
            self.file.seek(io::SeekFrom::Start(self.start))?;
            self.len = 0;
            self.pos = (target - self.start) as usize;
        }
        Ok(target)
    }

    /// Up to `out.len()` bytes; with `peek`, without moving on.
    fn take(&mut self, out: &mut [u8], peek: bool) -> io::Result<usize> {
        let at = self.start + self.pos as u64;
        let mut n = 0;
        while n < out.len() {
            let have = self.ahead()?;
            if have.is_empty() {
                break;
            }
            let k = have.len().min(out.len() - n);
            out[n..n + k].copy_from_slice(&have[..k]);
            self.pos += k;
            n += k;
        }
        if peek {
            self.seek_to(ZSeekFrom::Start(at))?;
        }
        Ok(n)
    }
}

/// The JPEG decoder reads through this directly: a byte is a check and an
/// index (through `BufRead`, zune's generic reader made each byte a
/// `read` into a one-byte buffer and a `fill_buf` to test for the end:
/// 1.7 million times for a 12 MP photo).
impl ZByteReaderTrait for CardReader {
    #[inline(always)]
    fn read_byte_no_error(&mut self) -> u8 {
        if self.pos < self.len {
            // SAFETY: `pos < len`, the buffer's filled part.
            let b = unsafe { *self.buf.as_mut_ptr().add(self.pos) };
            self.pos += 1;
            return b;
        }
        match self.ahead() {
            Ok(&[b, ..]) => {
                self.pos += 1;
                b
            }
            _ => 0,
        }
    }

    fn read_exact_bytes(&mut self, buf: &mut [u8]) -> Result<(), ZByteIoError> {
        let n = self.take(buf, false).map_err(ZByteIoError::StdIoError)?;
        if n < buf.len() {
            return Err(ZByteIoError::NotEnoughBytes(n, buf.len()));
        }
        Ok(())
    }

    fn read_bytes(&mut self, buf: &mut [u8]) -> Result<usize, ZByteIoError> {
        self.take(buf, false).map_err(ZByteIoError::StdIoError)
    }

    fn peek_bytes(&mut self, buf: &mut [u8]) -> Result<usize, ZByteIoError> {
        self.take(buf, true).map_err(ZByteIoError::StdIoError)
    }

    fn peek_exact_bytes(&mut self, buf: &mut [u8]) -> Result<(), ZByteIoError> {
        let n = self.take(buf, true).map_err(ZByteIoError::StdIoError)?;
        if n < buf.len() {
            return Err(ZByteIoError::NotEnoughBytes(n, buf.len()));
        }
        Ok(())
    }

    fn z_seek(&mut self, from: ZSeekFrom) -> Result<u64, ZByteIoError> {
        self.seek_to(from).map_err(ZByteIoError::StdIoError)
    }

    #[inline(always)]
    fn is_eof(&mut self) -> Result<bool, ZByteIoError> {
        if self.pos < self.len {
            return Ok(false);
        }
        self.ahead()
            .map(|b| b.is_empty())
            .map_err(ZByteIoError::StdIoError)
    }

    fn z_position(&mut self) -> Result<u64, ZByteIoError> {
        Ok(self.start + self.pos as u64)
    }

    fn read_remaining(&mut self, sink: &mut Vec<u8>) -> Result<usize, ZByteIoError> {
        let mut n = 0;
        loop {
            let have = self.ahead().map_err(ZByteIoError::StdIoError)?;
            if have.is_empty() {
                return Ok(n);
            }
            let k = have.len();
            sink.extend_from_slice(have);
            self.pos += k;
            n += k;
        }
    }
}

/// Changes when the pictures changed.
pub fn version() -> u32 {
    VERSION.load(Ordering::Relaxed)
}

/// Photos still being converted.
pub fn pending() -> u32 {
    PENDING.load(Ordering::Relaxed)
}

/// How far photo `name` is from being shown, per mille: its conversion
/// (0 while it waits for its turn or for memory). A photo AirDrop just
/// delivered continues the bar of its arrival: its conversion fills the
/// part after [`ARRIVAL_SHARE`].
pub fn progress(name: &str) -> u32 {
    let converted = if lock(&CONVERTING).as_deref() == Some(name) {
        PROGRESS.load(Ordering::Relaxed)
    } else {
        0
    };
    if lock(&RECEIVED).iter().any(|r| r == name) {
        ARRIVAL_SHARE + converted * (1000 - ARRIVAL_SHARE) / 1000
    } else {
        converted
    }
}

/// The part of a received photo's bar (per mille) its arrival fills: it
/// takes far longer than the conversion (~20 s against ~3 s for 12 MP).
pub const ARRIVAL_SHARE: u32 = 800;

/// How far a photo arriving by AirDrop is ([`progress`]'s scale).
pub fn arrival_progress(p: &wakey_core::airdrop::Progress) -> u32 {
    (u64::from(p.got) * u64::from(ARRIVAL_SHARE) / u64::from(p.size.max(1))) as u32
}

/// Photos AirDrop delivered that are not converted yet: their bars go on
/// from their arrival's.
static RECEIVED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// AirDrop kept these files (photos among them): [`progress`] continues
/// the photos' bars (the other files are not kept here: nothing would take
/// them out again).
pub fn received(names: &[String]) {
    lock(&RECEIVED).extend(
        names
            .iter()
            .filter(|n| wakey_core::airdrop::kind(n) == Some(wakey_core::airdrop::Kind::Photo))
            .cloned(),
    );
}

/// Time the conversion waited for the card (µs): its writes run beside
/// the decoding, on their own thread ([`PictureFile`]).
static WAIT_US: AtomicU32 = AtomicU32::new(0);
/// Of that, the wait at the end, for the last writes.
static FINISH_US: AtomicU32 = AtomicU32::new(0);

/// A write for the picture's writer thread: a block (its address) or a
/// few bytes of the thumbnail, at their file position.
enum PictureWrite {
    Block { at: usize, addr: usize, len: usize },
    Bytes { at: usize, bytes: Vec<u8> },
}

/// A picture's file as it is written ([`photo::PictureOut`]), on a thread
/// of its own (`picture-writer`) while the conversion goes on: what comes
/// in order (the header and the pixel rows) is collected in blocks of
/// cache-line aligned PSRAM and written whole at block-aligned positions,
/// which FatFs hands to the SD driver's DMA as they are (from an unaligned
/// buffer it copies every write through a small bounce buffer: 5 s for a
/// picture). [`BLOCKS`](Self::BLOCKS) blocks circulate: the conversion
/// waits only when the card is that far behind. The thumbnail's rows,
/// which come while the pixels are still being written, go straight to
/// their place. Counts the bytes for [`progress`] (the picture's rows come
/// as the photo is decoded, so they are its progress).
struct PictureFile {
    to_writer: Option<std::sync::mpsc::SyncSender<PictureWrite>>,
    free: Receiver<usize>,
    writer: Option<std::thread::JoinHandle<io::Result<()>>>,
    /// The block size, the block being filled (address), its file
    /// position and how full.
    block: usize,
    cur: usize,
    start: usize,
    len: usize,
    /// All blocks, one allocation (freed after the writer is joined:
    /// fields drop after [`Drop::drop`]).
    _region: PsramBuffer,
}

impl PictureFile {
    const BLOCKS: usize = 2;

    fn create(path: &std::path::Path) -> io::Result<Self> {
        let block = BLOCK_BYTES;
        let region = PsramBuffer::new(block * Self::BLOCKS, esp_idf_svc::sys::MALLOC_CAP_DMA)
            .ok_or_else(|| io::Error::other("no PSRAM for the picture's blocks"))?;
        let mut file = File::create(path)?;
        let (to_writer, from_main) =
            std::sync::mpsc::sync_channel::<PictureWrite>(Self::BLOCKS + 8);
        let (to_main, free) = std::sync::mpsc::sync_channel::<usize>(Self::BLOCKS);
        let base = region.as_mut_ptr() as usize;
        for k in 1..Self::BLOCKS {
            let _ = to_main.send(base + k * block);
        }
        // On the other core: the SD driver keeps the core busy while the
        // card writes, and beside the conversion on core 1 it took a third
        // of the decoding's time.
        let writer = Thread::new(c"picture-writer", 6144)
            .core(Core::Core0)
            .priority(2)
            .spawn(move || {
                let mut pos = 0;
                while let Ok(w) = from_main.recv() {
                    let t = Instant::now();
                    let (at, len) = match &w {
                        PictureWrite::Block { at, len, .. } => (*at, *len),
                        PictureWrite::Bytes { at, bytes } => (*at, bytes.len()),
                    };
                    if at != pos {
                        file.seek(io::SeekFrom::Start(at as u64))?;
                    }
                    match &w {
                        PictureWrite::Block { addr, len, .. } => {
                            // SAFETY: the block is this thread's until sent
                            // back, and `len` bytes of it are filled.
                            let data =
                                unsafe { core::slice::from_raw_parts(*addr as *const u8, *len) };
                            file.write_all(data)?;
                        }
                        PictureWrite::Bytes { bytes, .. } => file.write_all(bytes)?,
                    }
                    pos = at + len;
                    add_time(&WRITE_US, t);
                    if let PictureWrite::Block { addr, .. } = w {
                        let _ = to_main.send(addr);
                    }
                }
                Ok(())
            })?;
        Ok(Self {
            to_writer: Some(to_writer),
            free,
            writer: Some(writer),
            block,
            cur: base,
            start: 0,
            len: 0,
            _region: region,
        })
    }

    fn send(&mut self, w: PictureWrite) -> io::Result<()> {
        match &self.to_writer {
            Some(tx) if tx.send(w).is_ok() => Ok(()),
            _ => Err(self.stopped()),
        }
    }

    /// The full block to the writer, and a free one to fill (waiting while
    /// the card is behind).
    fn pass(&mut self) -> io::Result<()> {
        let (at, addr, len) = (self.start, self.cur, self.len);
        self.send(PictureWrite::Block { at, addr, len })?;
        self.start += len;
        self.len = 0;
        let t = Instant::now();
        let next = self.free.recv();
        add_time(&WAIT_US, t);
        match next {
            Ok(b) => {
                self.cur = b;
                Ok(())
            }
            Err(_) => Err(self.stopped()),
        }
    }

    /// The rest to the card; waits until all is written.
    fn finish(mut self) -> io::Result<()> {
        if self.len > 0 {
            let (at, addr, len) = (self.start, self.cur, self.len);
            self.send(PictureWrite::Block { at, addr, len })?;
        }
        let t = Instant::now();
        let result = self.join();
        add_time(&FINISH_US, t);
        result
    }

    /// The writer ended early: its error.
    fn stopped(&mut self) -> io::Error {
        self.join()
            .err()
            .unwrap_or_else(|| io::Error::other("the picture's writer stopped"))
    }

    fn join(&mut self) -> io::Result<()> {
        self.to_writer = None;
        match self.writer.take() {
            Some(w) => w
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("the picture's writer panicked"))),
            None => Ok(()),
        }
    }
}

impl Drop for PictureFile {
    fn drop(&mut self) {
        // The writer still uses the blocks: it ends before they are freed.
        let _ = self.join();
    }
}

impl photo::PictureOut for PictureFile {
    fn write_at(&mut self, at: usize, mut bytes: &[u8]) -> io::Result<()> {
        if at != self.start + self.len {
            // Out of order (the thumbnail): its own write.
            return self.send(PictureWrite::Bytes {
                at,
                bytes: bytes.to_vec(),
            });
        }
        while !bytes.is_empty() {
            let take = (self.block - self.len).min(bytes.len());
            // SAFETY: `cur` is a block of `block` bytes this side owns until
            // passed; `len + take` stays within it.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    (self.cur as *mut u8).add(self.len),
                    take,
                )
            };
            self.len += take;
            bytes = &bytes[take..];
            if self.len == self.block {
                self.pass()?;
            }
        }
        let permille = ((self.start + self.len) * 1000 / photo::PIXEL_BYTES).min(1000);
        PROGRESS.store(permille as u32, Ordering::Relaxed);
        Ok(())
    }
}

/// Photos that could not be converted (their names).
pub fn failed() -> Vec<String> {
    FAILED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The pictures ready to show, in the order of their photos' names
/// (whole ones of this version only).
pub fn pictures() -> Vec<PathBuf> {
    let mut list = picture_files();
    list.retain(|p| {
        let photo = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        !deleting(photo)
            && File::open(p)
                .ok()
                .and_then(|mut f| read_header(&mut f))
                .is_some()
    });
    list
}

/// Every picture file, whole or not.
fn picture_files() -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = fs::read_dir(sd::path(PICTURES))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == PICTURE_EXT))
        .collect();
    list.sort();
    list
}

/// A picture's header, `None` if the file is not a whole picture of this
/// version.
pub fn read_header(file: &mut File) -> Option<Header> {
    let mut b = [0u8; HEADER_BYTES];
    file.read_exact(&mut b).ok()?;
    let header = Header::parse(&b)?;
    let len = file.metadata().ok()?.len();
    (len == photo::FILE_BYTES as u64).then_some(header)
}

/// A photo that waits for memory is tried again after this long.
const RETRY: Duration = Duration::from_secs(20);
/// Memory left over while converting (bytes): for what else runs (a Wi-Fi
/// session's TLS, the UI).
const SPARE: usize = 192 * 1024;
/// More than this never fits: ~1.36 MB of PSRAM is free while the clock
/// runs, less the read and write buffers and [`SPARE`] leaves ~1.07 MB. A
/// photo that needs more fails instead of waiting for ever. A YCbCr photo
/// needs ~0.2 MB whatever its size (decoded smaller the larger it is), so
/// only a large CMYK or Adobe RGB photo (RGB bands: ~165 bytes per pixel
/// of width and more) is turned away.
const MAX_NEED: usize = 900 * 1024;

/// Runs `f` on a thread with the stack the JPEG decoder needs (`photo-
/// convert`, core 1, priority 1, 96 KiB in PSRAM), and waits for it; `None`
/// if the thread could not be started (PSRAM short, e.g. during a TIDAL
/// download). The decoder keeps its tables in itself (~25 KB on the
/// stack), and parsing the headers moves them around in one frame of
/// ~39 KB: 64 KiB overflowed once the inlining changed, ~48 KiB are used
/// (`photo-bench` logs it). Only while it converts: a thread waiting with
/// such a stack held 96 KiB of PSRAM for good.
fn on_big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let spawned = Thread::new(c"photo-convert", 96 * 1024)
        .core(Core::Core1)
        .priority(1)
        .stack_in_psram()
        .spawn(f);
    match spawned {
        Ok(t) => t.join().ok(),
        Err(e) => {
            log::warn!("photos: no thread to convert on: {e}; later");
            None
        }
    }
}

fn run(rx: Receiver<Command>) {
    let _ = fs::create_dir_all(sd::path(PICTURES));
    #[cfg(feature = "photo-bench")]
    on_big_stack(bench);
    let mut waiting = false;
    loop {
        let command = if waiting {
            match rx.recv_timeout(RETRY) {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => Command::Scan,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(c) => c,
                Err(_) => return,
            }
        };
        // A burst of scans (several photos in one transfer) is one.
        let mut delete = Vec::new();
        for c in core::iter::once(command).chain(core::iter::from_fn(|| rx.try_recv().ok())) {
            if let Command::Delete(names) = c {
                delete.extend(names);
            }
        }
        if !delete.is_empty() {
            delete_photos(&delete);
        }
        // Not started (no memory now): tried again after RETRY.
        waiting = on_big_stack(convert_new).unwrap_or(true);
    }
}

/// True if `need` bytes ([`photo::memory_needed`]) can be taken now: free
/// PSRAM beyond [`SPARE`], in blocks large enough for the decoder's largest
/// buffers. `need` counts the reader's buffer, which [`convert`] holds
/// already when it asks: counted twice, a 12 MP photo (1107 KiB) waited
/// for ~100 KiB that were never needed and was never converted.
fn room(need: usize) -> bool {
    use esp_idf_svc::sys::{self, MALLOC_CAP_SPIRAM};
    // SAFETY: plain queries of the heap allocator.
    let (free, block) = unsafe {
        (
            sys::heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
            sys::heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM),
        )
    };
    let more = need.saturating_sub(READ_BYTES);
    let ok = free >= more + SPARE && block >= more / 3;
    if ok {
        RESERVED.store(more, Ordering::Relaxed);
    } else {
        log::info!(
            "photos: {} KiB more needed (and {} KiB to spare), PSRAM {} KiB free, largest {} KiB",
            more / 1024,
            SPARE / 1024,
            free / 1024,
            block / 1024
        );
    }
    ok
}

/// The photos in `images/`, newest first (by their files' time; by name
/// where it is the same): what just arrived shows first and is converted
/// first.
///
/// Read from the card once per scan and per deletion ([`read_photos`]):
/// the lists of the Photos tab and the grid ask on the UI thread at every
/// change, and each file's time is a FatFs directory search.
fn photos() -> Vec<String> {
    let mut cached = lock(&PHOTOS);
    cached.get_or_insert_with(read_photos).clone()
}

/// [`photos`] as last read; `None`: to be read again.
static PHOTOS: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// What is in `images/` may have changed (a scan: start, a photo kept by
/// AirDrop; a deletion): [`photos`] reads it again.
fn forget_photos() {
    *lock(&PHOTOS) = None;
}

fn read_photos() -> Vec<String> {
    let mut photos: Vec<(std::time::SystemTime, String)> = fs::read_dir(sd::path(DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            let name = e.file_name().into_string().ok()?;
            let photo = !name.starts_with('.')
                && wakey_core::airdrop::kind(&name) == Some(wakey_core::airdrop::Kind::Photo);
            photo.then(|| (meta.modified().unwrap_or(std::time::UNIX_EPOCH), name))
        })
        .collect();
    photos.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    photos.into_iter().map(|(_, name)| name).collect()
}

fn picture_path(photo: &str) -> PathBuf {
    sd::path(PICTURES).join(format!("{photo}.{PICTURE_EXT}"))
}

fn has_picture(photo: &str) -> bool {
    File::open(picture_path(photo))
        .ok()
        .and_then(|mut f| read_header(&mut f))
        .is_some()
}

/// Converts what has no picture yet; true if a photo waits for memory.
fn convert_new() -> bool {
    forget_photos();
    let names = photos();
    // Pictures whose photo is gone.
    for picture in picture_files() {
        let photo = picture
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if !names.iter().any(|n| n == photo) {
            log::info!("photos: {photo} is gone, its picture too");
            let _ = fs::remove_file(&picture);
            VERSION.fetch_add(1, Ordering::Relaxed);
        }
    }
    let failed = failed();
    let todo: Vec<&String> = names
        .iter()
        .filter(|n| !failed.contains(n) && !deleting(n) && !has_picture(n))
        .collect();
    PENDING.store(todo.len() as u32, Ordering::Relaxed);
    let mut waiting = false;
    for name in todo {
        if deleting(name) {
            // Asked to be deleted meanwhile (deleted after this run).
            PENDING.fetch_sub(1, Ordering::Relaxed);
            continue;
        }
        let t = Instant::now();
        log::info!("photos: converting {name}");
        PROGRESS.store(0, Ordering::Relaxed);
        *lock(&CONVERTING) = Some(name.clone());
        let result = convert(name);
        *lock(&CONVERTING) = None;
        match result {
            Err(photo::Error::Memory(need)) if need <= MAX_NEED => {
                log::info!(
                    "photos: {name} waits: needs {} KiB, not free now",
                    need / 1024
                );
                waiting = true;
                continue;
            }
            Ok(h) => {
                log::info!(
                    "photos: {name} converted in {} ms (orientation {})",
                    t.elapsed().as_millis(),
                    h.orientation
                );
                VERSION.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => {
                // Also a photo larger than this clock can ever take.
                log::warn!("photos: {name}: {e}");
                lock(&FAILED).push(name.clone());
                // The lists show it as failed now.
                VERSION.fetch_add(1, Ordering::Relaxed);
            }
        }
        lock(&RECEIVED).retain(|r| r != name);
        PENDING.fetch_sub(1, Ordering::Relaxed);
    }
    waiting
}

/// `images/<name>` → its picture, through a part file renamed at the end.
fn convert(name: &str) -> Result<Header, photo::Error> {
    convert_to(&sd::path(DIR).join(name), &picture_path(name))
}

/// Feature `photo-bench`: photo `WAKEY_PHOTO_BENCH` (at build time) or the
/// first photo in `images/` converted four times at start (the first a
/// warm-up) (into a hidden picture, deleted after), each logged with
/// its time and memory (`convert_to`).
#[cfg(feature = "photo-bench")]
// Its own frame: inlined, its decoder's ~25 KB of tables would sit on the
// stack next to the conversion's (a stack overflow).
#[inline(never)]
fn bench() {
    // The photo named at build time, or the first.
    let names = photos();
    let wanted = option_env!("WAKEY_PHOTO_BENCH");
    let Some(name) = names
        .iter()
        .find(|n| Some(n.as_str()) == wanted)
        .or(names.first())
        .cloned()
    else {
        log::warn!("photo bench: no photo in images/");
        return;
    };
    log::info!("photo bench: {name} (photos: {names:?})");
    let target = sd::path(PICTURES).join(format!(".bench.{PICTURE_EXT}"));
    // The first run warms up (the UI starts beside it).
    for run in 1..=4 {
        let t = Instant::now();
        match convert_to(&sd::path(DIR).join(&name), &target) {
            Ok(_) => log::info!(
                "photo bench: {name} run {run}: {} ms",
                t.elapsed().as_millis()
            ),
            Err(e) => log::warn!("photo bench: {name} run {run}: {e}"),
        }
    }
    let _ = fs::remove_file(&target);
    bench_decode(&sd::path(DIR).join(&name));
    // SAFETY: a query about the calling task.
    let unused = unsafe { esp_idf_svc::sys::uxTaskGetStackHighWaterMark(core::ptr::null_mut()) };
    log::info!("photo bench: stack never used: {unused} bytes of 96 KiB");
}

/// Feature `photo-bench`: decoding the photo's cropped rows at half size
/// without the rest of the conversion: Huffman only (every block parsed
/// and dropped), then with the IDCT.
#[cfg(feature = "photo-bench")]
// Its own frame: inlined, its decoder's ~25 KB of tables would sit on the
// stack next to the conversion's (a stack overflow).
#[inline(never)]
fn bench_decode(source: &std::path::Path) {
    use photo::DecodeStage;
    for stage in [
        DecodeStage::Parse,
        DecodeStage::Coefficients,
        DecodeStage::Idct,
    ] {
        let reader = match File::open(source).and_then(CardReader::new) {
            Ok(r) => r,
            Err(e) => {
                log::warn!("photo bench: decode: {e}");
                return;
            }
        };
        READ_US.store(0, Ordering::Relaxed);
        let t = Instant::now();
        let result = photo::decode_only(reader, stage);
        log::info!(
            "photo bench: decode, {stage:?}: {} ms (read {} ms): scale {result:?}",
            t.elapsed().as_millis(),
            READ_US.load(Ordering::Relaxed) / 1000
        );
    }
}

/// `source` → its picture `target`, through a part file renamed at the
/// end. Logs where the time went (reading, writing, the rest: decoding and
/// shrinking) and the most PSRAM it took.
fn convert_to(source: &std::path::Path, target: &std::path::Path) -> Result<Header, photo::Error> {
    use esp_idf_svc::sys::{self, MALLOC_CAP_SPIRAM};
    let part = target.with_extension("part");
    let started = Instant::now();
    READ_US.store(0, Ordering::Relaxed);
    WRITE_US.store(0, Ordering::Relaxed);
    WAIT_US.store(0, Ordering::Relaxed);
    FINISH_US.store(0, Ordering::Relaxed);
    // SAFETY: plain queries of the heap allocator; the monitor only
    // changes what `heap_caps_get_minimum_free_size` reports.
    let free_before = unsafe {
        sys::heap_caps_monitor_local_minimum_free_size_start();
        sys::heap_caps_get_free_size(MALLOC_CAP_SPIRAM)
    };
    let result = convert_parts(source, target, &part);
    // SAFETY: as above.
    let least = unsafe {
        let least = sys::heap_caps_get_minimum_free_size(MALLOC_CAP_SPIRAM);
        sys::heap_caps_monitor_local_minimum_free_size_stop();
        least
    };
    let ms = |a: &AtomicU32| a.load(Ordering::Relaxed) / 1000;
    let (read, write, wait, finish) = (ms(&READ_US), ms(&WRITE_US), ms(&WAIT_US), ms(&FINISH_US));
    let total = started.elapsed().as_millis() as u32;
    // The rows are written from inside the averaging: its waits for a free
    // block are in its time.
    let (shrink, emit) = photo::last_shrink_time();
    let (shrink, emit) = (shrink.as_millis() as u32, emit.as_millis() as u32);
    log::info!(
        "photos: {total} ms: read {read} ms, decode {} ms, shrink {} ms (rows {} ms), waiting for the card {} ms (writing {write} ms beside); PSRAM {} KiB at most",
        total.saturating_sub(read + shrink + finish),
        shrink.saturating_sub(wait),
        emit.saturating_sub(wait),
        wait + finish,
        free_before.saturating_sub(least) / 1024
    );
    result
}

fn convert_parts(
    source: &std::path::Path,
    target: &std::path::Path,
    part: &std::path::Path,
) -> Result<Header, photo::Error> {
    let reader = CardReader::new(File::open(source)?)?;
    let mut writer = PictureFile::create(part)?;
    let result = photo::convert_within(reader, &mut writer, room);
    // Taken and given back: nothing more to leave free.
    RESERVED.store(0, Ordering::Relaxed);
    let result = result.and_then(|h| {
        writer.finish()?;
        Ok(h)
    });
    match result {
        Ok(h) => {
            // FAT's rename does not replace: a picture of an older version
            // (or of a photo sent again) goes first.
            let _ = fs::remove_file(target);
            fs::rename(part, target)?;
            Ok(h)
        }
        Err(e) => {
            let _ = fs::remove_file(part);
            Err(e)
        }
    }
}

fn delete_photos(names: &[String]) {
    let mut n = 0;
    for name in names {
        // Only names of photos: never a path out of `images/`.
        if name.contains(['/', '\\']) || name.starts_with('.') {
            continue;
        }
        if fs::remove_file(sd::path(DIR).join(name)).is_ok() {
            n += 1;
        }
        let _ = fs::remove_file(picture_path(name));
    }
    // Read again without them, before they stop being hidden (`DELETING`)
    // and the lists are told (`VERSION`).
    forget_photos();
    lock(&FAILED).retain(|f| !names.contains(f));
    lock(&DELETING).retain(|d| !names.contains(d));
    // Deleted before their conversion: never taken out by it.
    lock(&RECEIVED).retain(|r| !names.contains(r));
    VERSION.fetch_add(1, Ordering::Relaxed);
    log::info!("photos: {n} deleted");
}

/// Feature `photo-demo`: two JPEGs from the build into `images/` (as
/// "demo <their file name>"), unless they are there.
#[cfg(feature = "photo-demo")]
pub fn demo() {
    let files: [(&str, &[u8]); 2] = [
        (
            env!("WAKEY_PHOTO_DEMO_A_NAME"),
            include_bytes!(env!("WAKEY_PHOTO_DEMO_A")),
        ),
        (
            env!("WAKEY_PHOTO_DEMO_B_NAME"),
            include_bytes!(env!("WAKEY_PHOTO_DEMO_B")),
        ),
    ];
    let _ = fs::create_dir_all(dir());
    for (name, bytes) in files {
        let path = dir().join(name);
        if !path.exists() {
            match fs::write(&path, bytes) {
                Ok(()) => log::info!("photos: {name} written"),
                Err(e) => log::warn!("photos: {name}: {e}"),
            }
        }
    }
}

/// Where the photos are, for AirDrop's store.
pub fn dir() -> PathBuf {
    sd::path(DIR)
}
