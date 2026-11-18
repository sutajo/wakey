//! Photos for the clock face's background: JPEGs in `images/` on the card
//! (received by AirDrop, or copied there), each converted once into a
//! screen-sized picture in `images/.wakey/` ([`wakey_core::photo`]), which
//! the clock face shows ([`crate::ui::backdrop`]).
//!
//! The conversion runs on a thread of its own, `photos` (core 1, priority 1,
//! below the audio decoder; a 12 MP photo takes a few seconds), woken by
//! [`scan`]: at start, and when AirDrop kept a photo. It converts the photos
//! that have no picture yet and deletes pictures whose photo is gone.

use crate::board::sd;
use crate::psram::PsramBuffer;
use crate::runtime::Thread;
use esp_idf_svc::hal::cpu::Core;
use std::fs::{self, File};
use std::io::{self, BufRead, BufWriter, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wakey_core::photo::{self, HEADER_BYTES, Header};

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

/// Starts the `photos` thread and its first scan.
pub fn start() {
    *THUMB_BUF.lock().unwrap_or_else(|e| e.into_inner()) =
        PsramBuffer::new(photo::THUMB_BYTES, esp_idf_svc::sys::MALLOC_CAP_DMA);
    let (tx, rx) = channel();
    if COMMANDS.set(Mutex::new(tx)).is_err() {
        log::error!("photos: started twice");
        return;
    }
    // The JPEG decoder keeps its tables in itself (~25 KB on the stack, as
    // for TIDAL's covers).
    let spawned = Thread::new(c"photos", 64 * 1024)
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

/// Converts what is new in `images/` (on the `photos` thread).
pub fn scan() {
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
/// first (a photo's conversion can hold ~1 MB for a while).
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
    /// File position of `buf[0]`; the file itself is at `start + len`.
    start: u64,
    len: usize,
    pos: usize,
}

impl CardReader {
    const CAP: usize = 64 * 1024;

    fn new(file: File) -> io::Result<Self> {
        let buf = PsramBuffer::new(Self::CAP, esp_idf_svc::sys::MALLOC_CAP_DMA)
            .ok_or_else(|| io::Error::other("no PSRAM for the reader"))?;
        Ok(Self {
            file,
            buf,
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
        // SAFETY: the buffer's CAP bytes, only used here.
        let all = unsafe { core::slice::from_raw_parts_mut(self.buf.as_mut_ptr(), Self::CAP) };
        while self.len < Self::CAP {
            match self.file.read(&mut all[self.len..]) {
                Ok(0) => break,
                Ok(n) => self.len += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        // No cache maintenance here: the SDMMC driver does it for its DMA,
        // and a part sector is copied by the CPU (see `with_thumbnail`).
        Ok(())
    }
}

impl Read for CardReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = {
            let have = self.fill_buf()?;
            let n = have.len().min(out.len());
            out[..n].copy_from_slice(&have[..n]);
            n
        };
        self.consume(n);
        Ok(n)
    }
}

impl io::BufRead for CardReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.pos >= self.len {
            self.refill()?;
        }
        let (pos, len) = (self.pos.min(self.len), self.len);
        Ok(&self.buffered()[pos..len])
    }

    fn consume(&mut self, n: usize) {
        self.pos += n;
    }
}

impl io::Seek for CardReader {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        let here = self.start + self.pos as u64;
        let target = match to {
            io::SeekFrom::Start(n) => n,
            io::SeekFrom::Current(d) => here
                .checked_add_signed(d)
                .ok_or_else(|| io::Error::other("seek before the start"))?,
            io::SeekFrom::End(d) => self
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
}

/// Changes when the pictures changed.
pub fn version() -> u32 {
    VERSION.load(Ordering::Relaxed)
}

/// Photos still being converted.
pub fn pending() -> u32 {
    PENDING.load(Ordering::Relaxed)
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
/// More than this never fits (~1.8 MB of PSRAM is free while the clock
/// runs): a 48 MP photo fails instead of waiting (24 MP at 4:2:0 needs
/// ~1.55 MB).
const MAX_NEED: usize = 1600 * 1024;

fn run(rx: Receiver<Command>) {
    let _ = fs::create_dir_all(sd::path(PICTURES));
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
        waiting = convert_new();
    }
}

/// True if `need` bytes can be taken now: free PSRAM beyond [`SPARE`], in
/// blocks large enough for the decoder's largest buffers.
fn room(need: usize) -> bool {
    use esp_idf_svc::sys::{self, MALLOC_CAP_SPIRAM};
    // SAFETY: plain queries of the heap allocator.
    let (free, block) = unsafe {
        (
            sys::heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
            sys::heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM),
        )
    };
    let ok = free >= need + SPARE && block >= need / 3;
    if ok {
        RESERVED.store(need, Ordering::Relaxed);
    }
    ok
}

/// The photos in `images/`, by name.
fn photos() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(sd::path(DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| {
            !n.starts_with('.')
                && wakey_core::airdrop::kind(n) == Some(wakey_core::airdrop::Kind::Photo)
        })
        .collect();
    names.sort();
    names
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
        match convert(name) {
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
        PENDING.fetch_sub(1, Ordering::Relaxed);
    }
    waiting
}

/// `images/<name>` → its picture, through a part file renamed at the end.
fn convert(name: &str) -> Result<Header, photo::Error> {
    let source = sd::path(DIR).join(name);
    let target = picture_path(name);
    let part = target.with_extension("part");
    let reader = CardReader::new(File::open(&source)?)?;
    let mut writer = BufWriter::with_capacity(32 * 1024, File::create(&part)?);
    let result = photo::convert_within(reader, &mut writer, room);
    // Taken and given back: nothing more to leave free.
    RESERVED.store(0, Ordering::Relaxed);
    let result = result.and_then(|h| {
        writer
            .into_inner()
            .map_err(|e| photo::Error::Write(e.into_error()))?;
        Ok(h)
    });
    match result {
        Ok(h) => {
            // FAT's rename does not replace: a picture of an older version
            // (or of a photo sent again) goes first.
            let _ = fs::remove_file(&target);
            fs::rename(&part, &target)?;
            Ok(h)
        }
        Err(e) => {
            let _ = fs::remove_file(&part);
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
    lock(&FAILED).retain(|f| !names.contains(f));
    lock(&DELETING).retain(|d| !names.contains(d));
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
