//! Photos for the clock face's background: a JPEG (from AirDrop or the
//! card) is converted once into a picture that fills the screen, so that
//! showing it is a plain copy.
//!
//! [`convert`] crops the JPEG to the screen's shape around its centre and
//! decodes only that, a row of MCUs at a time, into its Y, Cb and Cr planes
//! as stored (the vendored `zune-jpeg`'s `decode_planes`): rows above the
//! crop skipped at restart markers without decoding (iPhones put one after
//! every row of MCUs), decoding stopped below it, and each block reduced
//! in its IDCT to 1/2, 1/4 or 1/8 as long as the picture stays covered
//! ([`scale_for`]: a 12 MP photo decodes to 2016 × 1134 for 1280 × 720).
//! It then shrinks the planes by averaging the pixels each output pixel
//! covers (Y, Cb and Cr each, then converted to RGB: linear, so the same as
//! converting first), darkens it ([`SHADE`]: the clock's white text stays
//! readable on a bright sky) and writes RGB565 with a 4 × 4 ordered dither
//! (a smooth sky would show bands otherwise). A 12 MP photo takes ~60 KiB
//! besides the I/O buffers.
//!
//! A thumbnail ([`THUMB_W`] × [`THUMB_H`] upright, the photo grid's tile)
//! follows the pixels in the same file, made from the same rows and
//! written to its place a few rows at a time ([`PictureOut::write_at`]).
//!
//! The picture is stored as the JPEG stores it, not turned upright: turning
//! by 90° needs the whole picture in memory, which the conversion does not
//! have. The header says how to turn it ([`Header::orientation`], from the
//! EXIF data); [`upright`] gives each stored pixel's place on the screen, and
//! the device turns the picture while it loads it.

use std::io;
// The reader the conversion takes, for readers of its own (the device's
// card reader).
pub use zune_core::bytestream::{ZByteIoError, ZByteReaderTrait, ZSeekFrom};
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// The screen, landscape.
pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 720;
/// Bytes of a converted picture's pixels.
pub const PIXEL_BYTES: usize = WIDTH * HEIGHT * 2;
/// The thumbnail, upright (the photo grid's tile, 16:9 like the screen).
pub const THUMB_W: usize = 282;
pub const THUMB_H: usize = 159;
/// Bytes of the thumbnail (RGB565), after the pixels.
pub const THUMB_BYTES: usize = THUMB_W * THUMB_H * 2;
/// Bytes of a whole converted file.
pub const FILE_BYTES: usize = HEADER_BYTES + PIXEL_BYTES + THUMB_BYTES;

/// File types taken as photos. HEIC (an iPhone's own format) is not: there
/// is no decoder for it here.
pub const EXTENSIONS: [&str; 2] = ["jpg", "jpeg"];

/// Brightness kept (of 256): the clock's text is white.
pub const SHADE: u32 = 176;

const MAGIC: &[u8; 4] = b"WKBG";
const VERSION: u8 = 3;
/// Bytes before the pixels: a whole card sector, so the pixels can be read
/// straight into memory by DMA (an unaligned file position goes through
/// the file system's one-sector buffer).
pub const HEADER_BYTES: usize = 512;

/// The largest photo taken (pixels): 48 MP and a little more.
const MAX_PIXELS: usize = 52_000_000;

/// A converted picture's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// As stored: [`WIDTH`] × [`HEIGHT`], or the other way round when the
    /// orientation turns it by 90°.
    pub width: u16,
    pub height: u16,
    /// EXIF orientation, 1–8 (1: as stored).
    pub orientation: u8,
}

impl Header {
    pub fn to_bytes(self) -> [u8; HEADER_BYTES] {
        let mut b = [0; HEADER_BYTES];
        b[..4].copy_from_slice(MAGIC);
        b[4] = VERSION;
        b[5] = self.orientation;
        b[6..8].copy_from_slice(&self.width.to_le_bytes());
        b[8..10].copy_from_slice(&self.height.to_le_bytes());
        b
    }

    /// The header of a converted file; `None` if it is not one (another
    /// version, a size that does not fill the screen).
    pub fn parse(b: &[u8]) -> Option<Self> {
        if b.len() < HEADER_BYTES || &b[..4] != MAGIC || b[4] != VERSION {
            return None;
        }
        let h = Self {
            orientation: b[5],
            width: u16::from_le_bytes([b[6], b[7]]),
            height: u16::from_le_bytes([b[8], b[9]]),
        };
        let (w, ht) = stored_size(h.orientation);
        (matches!(h.orientation, 1..=8) && usize::from(h.width) == w && usize::from(h.height) == ht)
            .then_some(h)
    }
}

/// Memory the conversion of a YCbCr or grey photo takes (bytes), whatever
/// its size beyond its planes: `planes` (the decoder's `planes_bytes` at
/// the conversion's scale: one row of MCUs of every component, a byte a
/// sample) and what hardly grows with the photo (the decoder's tables,
/// the row sums, the thumbnail, the device's 64 KiB read buffer). Not the
/// output's buffers: the caller has them before it asks.
pub fn planes_memory(planes: usize) -> usize {
    planes + PLANES_FIXED
}

/// [`planes_memory`] without the planes: ~50 KiB measured on the device
/// (a 12 MP 4:2:0 photo: 202 KiB at most, of which 64 KiB read buffer,
/// 64 KiB the picture's write blocks, 24 KiB planes), the 64 KiB read
/// buffer, and some room.
const PLANES_FIXED: usize = 128 * 1024;

/// Memory the conversion of an RGB band photo (not YCbCr or grey: CMYK,
/// Adobe RGB) `width` pixels wide takes (bytes), whatever its height: the
/// decoder's buffers for one band of lines, which
/// grow with the vertical sampling `v_max` (lines per row of MCUs / 8).
/// Measured peaks at 4032 px with the thumbnail and a 32 KiB read buffer:
/// 449 KiB at 4:4:4, 694 KiB at 4:2:2, 1028 KiB at 4:2:0, 1776 KiB at
/// 1 × 4 (the device's reader buffers 64 KiB).
pub fn memory_needed(width: usize, v_max: usize) -> usize {
    let per_px = match v_max {
        0 | 1 => 165,
        2 => 265,
        3 => 360,
        _ => 455,
    };
    width * per_px + 64 * 1024
}

/// Why a photo could not be converted.
#[derive(Debug)]
pub enum Error {
    /// Not a JPEG this decoder reads (progressive, broken, too large).
    Decode(String),
    /// Not enough memory now for a photo this wide ([`memory_needed`]
    /// bytes): try again later.
    Memory(usize),
    Write(io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Decode(why) => write!(f, "cannot decode: {why}"),
            Self::Memory(need) => write!(f, "needs {} KiB, not free now", need / 1024),
            Self::Write(e) => write!(f, "cannot write: {e}"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Write(e)
    }
}

/// The size a picture is stored in for `orientation`: turned by 90° (5–8),
/// it is as high as the screen is wide.
fn stored_size(orientation: u8) -> (usize, usize) {
    if orientation >= 5 {
        (HEIGHT, WIDTH)
    } else {
        (WIDTH, HEIGHT)
    }
}

/// The size the thumbnail is stored in for `orientation` (turned as the
/// picture).
pub fn thumb_size(orientation: u8) -> (usize, usize) {
    if orientation >= 5 {
        (THUMB_H, THUMB_W)
    } else {
        (THUMB_W, THUMB_H)
    }
}

/// Where the stored pixel (`x`, `y`) of a picture `w` × `h` goes on the
/// upright picture, for EXIF `orientation`.
pub fn upright(orientation: u8, w: usize, h: usize, x: usize, y: usize) -> (usize, usize) {
    match orientation {
        2 => (w - 1 - x, y),
        3 => (w - 1 - x, h - 1 - y),
        4 => (x, h - 1 - y),
        5 => (y, x),
        6 => (h - 1 - y, x),
        7 => (h - 1 - y, w - 1 - x),
        8 => (y, w - 1 - x),
        _ => (x, y),
    }
}

/// The stored pixel that goes to (`ux`, `uy`) of the upright picture (the
/// inverse of [`upright`]; `w` × `h` is the stored size).
pub fn stored_at(orientation: u8, w: usize, h: usize, ux: usize, uy: usize) -> (usize, usize) {
    match orientation {
        2 => (w - 1 - ux, uy),
        3 => (w - 1 - ux, h - 1 - uy),
        4 => (ux, h - 1 - uy),
        5 => (uy, ux),
        6 => (uy, h - 1 - ux),
        7 => (w - 1 - uy, h - 1 - ux),
        8 => (w - 1 - uy, ux),
        _ => (ux, uy),
    }
}

/// The orientation tag (0x0112) of an EXIF block (as `zune-jpeg` hands it
/// out: from "Exif\0\0" or from the TIFF header); 1 if there is none.
pub fn exif_orientation(exif: &[u8]) -> u8 {
    let tiff = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    let little = match tiff.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return 1,
    };
    let u16_at = |i: usize| -> Option<u16> {
        // Checked: an offset from the file may be anything (32-bit usize
        // on the device).
        let b = tiff.get(i..i.checked_add(2)?)?;
        Some(if little {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        })
    };
    let u32_at = |i: usize| -> Option<u32> {
        let b = tiff.get(i..i.checked_add(4)?)?;
        let b = [b[0], b[1], b[2], b[3]];
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let find = || -> Option<u8> {
        let ifd = u32_at(4)? as usize;
        let entries = u16_at(ifd)?;
        (0..usize::from(entries))
            .filter_map(|n| ifd.checked_add(2 + n * 12))
            .find(|&e| u16_at(e) == Some(0x0112))
            .and_then(|e| u16_at(e.checked_add(8)?))
            .and_then(|v| u8::try_from(v).ok())
            .filter(|v| (1..=8).contains(v))
    };
    find().unwrap_or(1)
}

/// The pixel ranges of the source that each of `n` output pixels averages:
/// `len` source pixels from `start`, at least one each (a photo smaller
/// than the screen repeats pixels).
fn spans(start: usize, len: usize, n: usize) -> Vec<(u16, u16)> {
    (0..n).map(|i| span(start, len, n, i)).collect()
}

/// [`spans`]' `i`th.
fn span(start: usize, len: usize, n: usize, i: usize) -> (u16, u16) {
    let a = start + i * len / n;
    let b = (start + (i + 1) * len / n).max(a + 1);
    (a as u16, b as u16)
}

/// 4 × 4 Bayer thresholds, in sixteenths of a step.
const BAYER: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// `v` (0–255 in sixteenths) to `bits` bits, dithered with threshold `t`
/// (0–15).
fn quantize(v: u32, bits: u32, t: i32) -> u16 {
    let max = (1u32 << bits) - 1;
    // v / 255 * max, in sixteenths (x / 255 exactly, without a division),
    // plus the threshold, then down.
    let scaled = ((u64::from(v * max) * 0x8080_8081) >> 39) as i32 + t;
    (scaled.max(0) as u32 / 16).min(max) as u16
}

/// RGB (sixteenths, shaded) to RGB565 with threshold `t`.
fn rgb565(px: [u32; 3], t: i32) -> u16 {
    quantize(px[0], 5, t) << 11 | quantize(px[1], 6, t) << 5 | quantize(px[2], 5, t)
}

/// Where a converted picture goes, by position: the header and the pixel
/// rows come front to back, the thumbnail's rows (which follow the pixels)
/// as they are done.
pub trait PictureOut {
    fn write_at(&mut self, at: usize, bytes: &[u8]) -> io::Result<()>;
}

impl PictureOut for Vec<u8> {
    fn write_at(&mut self, at: usize, bytes: &[u8]) -> io::Result<()> {
        if self.len() < at + bytes.len() {
            self.resize(at + bytes.len(), 0);
        }
        self[at..at + bytes.len()].copy_from_slice(bytes);
        Ok(())
    }
}

/// Thumbnail rows written at once.
const THUMB_ROWS_AT_ONCE: usize = 8;

/// The thumbnail, collected from the picture's rows as they are made:
/// each of its pixels averages the picture's pixels it covers. Its rows
/// go out a few at a time.
struct Thumb {
    w: usize,
    /// The thumbnail column of each picture column, and the last picture
    /// row of each thumbnail row.
    col_of: Vec<u16>,
    row_end: Vec<u16>,
    acc: Vec<[u32; 4]>,
    ty: usize,
    /// Rows done and not written yet (RGB565, little-endian, as stored),
    /// from row `first`.
    rows: Vec<u8>,
    first: usize,
}

impl Thumb {
    fn new(orientation: u8, tw: usize, th: usize) -> Self {
        let (w, h) = thumb_size(orientation);
        let mut col_of = vec![0; tw];
        for tx in 0..w {
            let (a, b) = span(0, tw, w, tx);
            col_of[usize::from(a)..usize::from(b).min(tw)].fill(tx as u16);
        }
        Self {
            w,
            col_of,
            row_end: (0..h).map(|ty| span(0, th, h, ty).1 - 1).collect(),
            acc: vec![[0; 4]; w],
            ty: 0,
            rows: Vec::with_capacity(w * 2 * THUMB_ROWS_AT_ONCE),
            first: 0,
        }
    }

    /// Picture pixel `ox` of the row being made (sixteenths, shaded).
    fn add(&mut self, ox: usize, px: [u32; 3]) {
        let a = &mut self.acc[usize::from(self.col_of[ox])];
        a[0] += px[0];
        a[1] += px[1];
        a[2] += px[2];
        a[3] += 1;
    }

    /// Picture row `oy` is made: a thumbnail row ends with it.
    fn row_done(&mut self, oy: usize, out: &mut impl PictureOut) -> io::Result<()> {
        if self.row_end.get(self.ty).map(|&e| usize::from(e)) != Some(oy) {
            return Ok(());
        }
        for (tx, a) in self.acc.iter_mut().enumerate() {
            let n = a[3].max(1);
            let px = [a[0] / n, a[1] / n, a[2] / n];
            let v = rgb565(px, BAYER[self.ty % 4][tx % 4]);
            self.rows.extend_from_slice(&v.to_le_bytes());
            *a = [0; 4];
        }
        self.ty += 1;
        if self.ty - self.first == THUMB_ROWS_AT_ONCE {
            self.flush(out)?;
        }
        Ok(())
    }

    /// The rows done so far to their place after the pixels.
    fn flush(&mut self, out: &mut impl PictureOut) -> io::Result<()> {
        out.write_at(
            HEADER_BYTES + PIXEL_BYTES + self.first * self.w * 2,
            &self.rows,
        )?;
        self.rows.clear();
        self.first = self.ty;
        Ok(())
    }
}

/// Converts the JPEG from `jpeg` into a picture (header, pixels and
/// thumbnail) on `out`. Reads the file once, a row of MCUs at a time.
pub fn convert<R: ZByteReaderTrait, W: PictureOut>(jpeg: R, out: &mut W) -> Result<Header, Error> {
    convert_within(jpeg, out, |_| true)
}

/// Time the last conversion spent averaging and writing rows (µs): the
/// rest of it is decoding.
static SHRINK_US: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Of that, the time spent on the finished rows (spans, colours, dither,
/// thumbnail, writing).
static EMIT_US: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// [`SHRINK_US`]: how long the last conversion averaged and wrote rows,
/// and of that, how long it spent on finished rows.
pub fn last_shrink_time() -> (std::time::Duration, std::time::Duration) {
    let us = |a: &std::sync::atomic::AtomicU32| {
        std::time::Duration::from_micros(u64::from(a.load(std::sync::atomic::Ordering::Relaxed)))
    };
    (us(&SHRINK_US), us(&EMIT_US))
}

/// Exact reciprocals for the averages: `x / n` is `x * INV[n] >> 32` for
/// the sums here (no division per pixel: slow on the device).
struct Reciprocals([u32; 256]);

impl Reciprocals {
    fn new() -> Self {
        let mut r = [0u32; 256];
        for (n, v) in r.iter_mut().enumerate().skip(2) {
            *v = (1u64 << 32).div_ceil(n as u64) as u32;
        }
        Self(r)
    }

    /// `x / n`, rounded down (one high multiply).
    #[inline(always)]
    fn div(&self, x: u32, n: u32) -> u32 {
        match (n, self.0.get(n as usize)) {
            (1, _) => x,
            (2.., Some(&inv)) => ((u64::from(x) * u64::from(inv)) >> 32) as u32,
            _ => x / n.max(1),
        }
    }
}

/// A channel's sums down the output row being collected (the lines that
/// make it added up), at the channel's own resolution: a sample covers
/// 2^`shift` columns.
#[derive(Default)]
struct Sums {
    v: Vec<u16>,
    shift: u32,
}

/// The output rows being collected from the photo's lines (in the
/// decoded image's coordinates: reduced by its scale), written out as each
/// is complete, with the thumbnail's share. A line is added into each
/// channel's [`Sums`] (a plain add along the line); the columns' spans are
/// summed once per output row, when it is complete.
struct Shrink<'a, W: PictureOut> {
    out: &'a mut W,
    cols: Vec<(u16, u16)>,
    /// The cropped lines (`rows_from`, `rows_len`) and the output rows
    /// they make: [`span`].
    rows_from: usize,
    rows_len: usize,
    th: usize,
    /// R, G, B, or Y, Cb, Cr (`channels` of them: 1 for grey).
    sums: [Sums; 3],
    channels: usize,
    /// Lines in the sums.
    lines: u32,
    /// The sums are Y, Cb, Cr (`Some(true)`), grey (`Some(false)`) or RGB.
    ycc: Option<bool>,
    oy: usize,
    line_out: Vec<u8>,
    thumb: Thumb,
    inv: Reciprocals,
    error: Option<Error>,
    emit_time: std::time::Duration,
    /// Every column's span is 1 or 2 pixels wide (the planes, reduced so
    /// that the picture is less than twice smaller): [`two_tap_sum`].
    two_taps: bool,
}

impl<W: PictureOut> Shrink<'_, W> {
    /// No more lines wanted (all rows written, or an error).
    fn done(&self) -> bool {
        self.oy >= self.th || self.error.is_some()
    }

    /// Line `y` of the (decoded) photo, lines in order: `add` adds it to
    /// the channels' sums.
    fn line(&mut self, y: usize, add: impl Fn(&mut [Sums; 3])) {
        // Every output row this line belongs to (more than one when the
        // photo is smaller than the screen).
        while !self.done() {
            let (a, b) = span(self.rows_from, self.rows_len, self.th, self.oy);
            let (a, b) = (usize::from(a), usize::from(b));
            if y < a {
                break;
            }
            add(&mut self.sums);
            self.lines += 1;
            if y + 1 < b {
                break;
            }
            let t = std::time::Instant::now();
            let emitted = self.emit();
            self.emit_time += t.elapsed();
            if let Err(e) = emitted {
                self.error = Some(Error::Write(e));
                return;
            }
            self.lines = 0;
            for s in &mut self.sums {
                s.v.fill(0);
            }
            self.oy += 1;
        }
    }

    /// The output row `oy` is complete: its pixels, dithered, out.
    fn emit(&mut self) -> io::Result<()> {
        let oy = self.oy;
        let bayer = &BAYER[oy % 4];
        for (ox, &(a, b)) in self.cols.iter().enumerate() {
            let (x0, x1) = (usize::from(a), usize::from(b));
            let n = self.lines * (x1 - x0) as u32;
            // Sixteenths of 0–255.
            let mut avg = [0u32; 3];
            for (v, s) in avg.iter_mut().zip(&self.sums).take(self.channels) {
                let sum = if self.two_taps {
                    two_tap_sum(&s.v, x0, x1 - x0, s.shift)
                } else {
                    span_sum(&s.v, x0, x1, s.shift)
                };
                *v = self.inv.div(sum * 16 + n / 2, n);
            }
            let rgb = match self.ycc {
                Some(true) => ycc_to_rgb(avg),
                Some(false) => [avg[0]; 3],
                None => avg,
            };
            // Shaded.
            let px = rgb.map(|v| v * SHADE / 256);
            self.thumb.add(ox, px);
            let v = rgb565(px, bayer[ox % 4]);
            self.line_out[ox * 2..ox * 2 + 2].copy_from_slice(&v.to_le_bytes());
        }
        self.out
            .write_at(HEADER_BYTES + oy * self.line_out.len(), &self.line_out)?;
        self.thumb.row_done(oy, self.out)
    }
}

/// Y, Cb, Cr to R, G, B (JFIF), all in sixteenths of 0–255. Linear: the
/// average of the converted pixels is the converted average, so the
/// conversion averages Y, Cb and Cr and converts each output pixel once.
fn ycc_to_rgb([y, cb, cr]: [u32; 3]) -> [u32; 3] {
    let (y, cb, cr) = (y as i32, cb as i32 - 128 * 16, cr as i32 - 128 * 16);
    // Factors in 1/65536.
    let r = y + ((91_881 * cr + 32_768) >> 16);
    let g = y - ((22_554 * cb + 46_802 * cr + 32_768) >> 16);
    let b = y + ((116_130 * cb + 32_768) >> 16);
    [r, g, b].map(|v| v.clamp(0, 255 * 16) as u32)
}

/// [`span_sum`] for a span `w` (1 or 2) pixels wide: two samples (the
/// second weighted 0 when one covers it all), no loop, no branch. The sums
/// have a sample of padding at the end.
#[inline(always)]
fn two_tap_sum(line: &[u16], x0: usize, w: usize, shift: u32) -> u32 {
    let s0 = x0 >> shift;
    let first = ((s0 + 1) << shift).min(x0 + w) - x0;
    u32::from(line[s0]) * first as u32 + u32::from(line[s0 + 1]) * (w - first) as u32
}

/// The sum of a channel's sums over the image's pixels `x0..x1`, where
/// each sample covers 2^`shift` pixels (sampling factors are powers of
/// two): each sample counted once for each pixel it covers. Shifts, no
/// divisions (slow on the device).
#[inline(always)]
fn span_sum(line: &[u16], x0: usize, x1: usize, shift: u32) -> u32 {
    if shift == 0 {
        return line[x0..x1].iter().map(|&v| u32::from(v)).sum();
    }
    let (s0, s1) = (x0 >> shift, (x1 - 1) >> shift);
    (s0..=s1)
        .map(|s| {
            let covered = x1.min((s + 1) << shift) - x0.max(s << shift);
            u32::from(line[s]) * covered as u32
        })
        .sum()
}

/// The largest reduction (1, 2, 4 or 8) at which the cropped `cw` × `ch`
/// still covers the `tw` × `th` picture: blocks are decoded that much
/// smaller (the IDCT of their lowest frequencies), and every output pixel
/// still averages at least one sample.
fn scale_for(cw: usize, ch: usize, tw: usize, th: usize) -> usize {
    [8, 4, 2]
        .into_iter()
        .find(|&s| cw / s >= tw && ch / s >= th)
        .unwrap_or(1)
}

/// [`convert`], once `room` agrees to the memory it needs (bytes, known
/// from the header); otherwise [`Error::Memory`] before anything is
/// allocated or written. A device without spare memory fails an
/// allocation by stopping.
///
/// A YCbCr or grey photo is decoded into its planes as the JPEG stores
/// them (`decode_planes`: Cb and Cr at their own resolution), reduced in
/// the IDCT ([`scale_for`]), only the cropped part (whole rows above it
/// skipped at restart markers, decoding stopped below it); the planes are
/// averaged and converted per output pixel. Other colour spaces (CMYK,
/// Adobe RGB) are decoded whole into RGB bands (`decode_rows`), which
/// takes many times as long and as much memory.
pub fn convert_within<R: ZByteReaderTrait, W: PictureOut>(
    jpeg: R,
    out: &mut W,
    room: impl FnOnce(usize) -> bool,
) -> Result<Header, Error> {
    convert_inner(jpeg, out, room, false)
}

/// How far [`decode_only`] goes with each block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeStage {
    /// Parsed and dropped.
    Parse,
    /// Its coefficients decoded, not transformed.
    Coefficients,
    /// Transformed into the planes.
    Idct,
}

/// Decodes the part of a YCbCr or grey photo that [`convert`] would, at
/// its scale, up to `stage`, the samples not used. To measure the decoder
/// on its own.
pub fn decode_only<R: ZByteReaderTrait>(jpeg: R, stage: DecodeStage) -> Result<usize, Error> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(jpeg, options);
    decoder
        .decode_headers()
        .map_err(|e| Error::Decode(format!("{e:?}")))?;
    let (sw, sh) = decoder
        .dimensions()
        .ok_or_else(|| Error::Decode("no size".into()))?;
    let orientation = decoder.exif().map_or(1, |e| exif_orientation(e));
    let (tw, th) = stored_size(orientation);
    let (cw, ch) = if sw * th >= sh * tw {
        (sh * tw / th, sh)
    } else {
        (sw, sw * th / tw)
    };
    let (cx, cy) = ((sw - cw) / 2, (sh - ch) / 2);
    let scale = scale_for(cw, ch, tw, th);
    let columns = if stage == DecodeStage::Parse {
        0..0
    } else {
        cx..cx + cw
    };
    let no_idct = stage == DecodeStage::Coefficients;
    decoder
        .decode_planes_with(scale, cy..cy + ch, columns, no_idct, &mut |_, _| {})
        .map_err(|e| Error::Decode(format!("{e:?}")))?;
    Ok(scale)
}

/// [`convert_within`]; `bands`: RGB bands whatever the colour space (the
/// tests compare both ways).
fn convert_inner<R: ZByteReaderTrait, W: PictureOut>(
    jpeg: R,
    out: &mut W,
    room: impl FnOnce(usize) -> bool,
    bands: bool,
) -> Result<Header, Error> {
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_max_width(16384)
        .set_max_height(16384);
    let mut decoder = JpegDecoder::new_with_options(jpeg, options);
    decoder
        .decode_headers()
        .map_err(|e| Error::Decode(format!("{e:?}")))?;
    let (sw, sh) = decoder
        .dimensions()
        .ok_or_else(|| Error::Decode("no size".into()))?;
    if sw == 0 || sh == 0 || sw * sh > MAX_PIXELS {
        return Err(Error::Decode(format!("{sw} × {sh} pixels")));
    }
    let ycc = match decoder.input_colorspace() {
        _ if bands => None,
        Some(ColorSpace::YCbCr) => Some(true),
        Some(ColorSpace::Luma) => Some(false),
        _ => None,
    };
    let orientation = decoder.exif().map_or(1, |e| exif_orientation(e));
    let (tw, th) = stored_size(orientation);
    // The largest centred part of the stored image with the target's
    // shape (exact in integers: tw · ch = th · cw up to rounding).
    let (cw, ch) = if sw * th >= sh * tw {
        (sh * tw / th, sh)
    } else {
        (sw, sw * th / tw)
    };
    let (cx, cy) = ((sw - cw) / 2, (sh - ch) / 2);
    let scale = if ycc.is_some() {
        scale_for(cw, ch, tw, th)
    } else {
        1
    };
    let need = match ycc {
        Some(_) => planes_memory(decoder.planes_bytes(scale)),
        None => memory_needed(sw, decoder.max_vertical_sample()),
    };
    if !room(need) {
        return Err(Error::Memory(need));
    }

    let header = Header {
        width: tw as u16,
        height: th as u16,
        orientation,
    };
    out.write_at(0, &header.to_bytes())?;

    let mut shrink = Shrink {
        out,
        cols: spans(cx / scale, cw / scale, tw),
        rows_from: cy / scale,
        rows_len: ch / scale,
        th,
        sums: Default::default(),
        channels: if ycc == Some(false) { 1 } else { 3 },
        lines: 0,
        ycc,
        oy: 0,
        line_out: vec![0u8; tw * 2],
        thumb: Thumb::new(orientation, tw, th),
        inv: Reciprocals::new(),
        error: None,
        emit_time: std::time::Duration::ZERO,
        two_taps: false,
    };
    shrink.two_taps = ycc.is_some() && shrink.cols.iter().all(|&(a, b)| b - a <= 2);
    let mut shrink_time = std::time::Duration::ZERO;
    let decoded = match ycc {
        Some(_) => decoder.decode_planes(scale, cy..cy + ch, cx..cx + cw, &mut |y0, planes| {
            let started = std::time::Instant::now();
            let h_max = planes.iter().map(|p| p.h).max().unwrap_or(1);
            let v_max = planes.iter().map(|p| p.v).max().unwrap_or(1);
            let pow2 = |n: usize| n.is_power_of_two();
            if planes.iter().any(|p| {
                h_max % p.h != 0 || v_max % p.v != 0 || !pow2(h_max / p.h) || !pow2(v_max / p.v)
            }) {
                shrink
                    .error
                    .get_or_insert(Error::Decode("sampling factors".into()));
                return;
            }
            for l in 0..v_max * 8 / scale {
                if shrink.done() {
                    return;
                }
                // Each plane's line for the decoded image's line `l` of
                // this row of MCUs.
                let mut lines: [&[u8]; 3] = [&[]; 3];
                for ((line, p), sums) in lines.iter_mut().zip(planes).zip(&mut shrink.sums) {
                    let at = (l >> (v_max / p.v).trailing_zeros()) * p.stride;
                    *line = &p.samples[at..at + p.stride];
                    if sums.v.len() != p.stride + 1 {
                        // The first row: as wide as the plane (and a
                        // sample of padding), a sample covering 2^shift
                        // columns.
                        sums.v = vec![0; p.stride + 1];
                        sums.shift = (h_max / p.h).trailing_zeros();
                    }
                }
                let lines = &lines[..planes.len().min(3)];
                shrink.line(y0 / scale + l, |sums| {
                    for (s, line) in sums.iter_mut().zip(lines) {
                        for (a, &b) in s.v.iter_mut().zip(line.iter()) {
                            *a += u16::from(b);
                        }
                    }
                });
            }
            shrink_time += started.elapsed();
        }),
        None => {
            for s in &mut shrink.sums {
                s.v = vec![0; sw];
            }
            let mut y = 0;
            decoder.decode_rows(&mut |band| {
                for line in band.chunks_exact(sw * 3) {
                    if shrink.done() || y >= sh {
                        return;
                    }
                    shrink.line(y, |sums| {
                        let [r, g, b] = sums;
                        for (((p, r), g), b) in line
                            .as_chunks::<3>()
                            .0
                            .iter()
                            .zip(&mut r.v)
                            .zip(&mut g.v)
                            .zip(&mut b.v)
                        {
                            *r += u16::from(p[0]);
                            *g += u16::from(p[1]);
                            *b += u16::from(p[2]);
                        }
                    });
                    y += 1;
                }
            })
        }
    };
    SHRINK_US.store(
        shrink_time.as_micros() as u32,
        std::sync::atomic::Ordering::Relaxed,
    );
    EMIT_US.store(
        shrink.emit_time.as_micros() as u32,
        std::sync::atomic::Ordering::Relaxed,
    );
    decoded.map_err(|e| Error::Decode(format!("{e:?}")))?;
    if let Some(e) = shrink.error {
        return Err(e);
    }
    if shrink.oy < th {
        return Err(Error::Decode(format!(
            "ends after {} of {th} rows",
            shrink.oy
        )));
    }
    shrink.thumb.flush(shrink.out)?;
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zune_core::bytestream::ZCursor;

    /// A 96 × 64 JPEG (4:2:0): left half red, right half blue, a white band
    /// along the top 8 lines.
    const PATTERN: &[u8] = include_bytes!("../testdata/photo-96x64.jpg");

    /// `jpeg` with an EXIF block that says `orientation` right after SOI.
    fn with_orientation(jpeg: &[u8], orientation: u16, little: bool) -> Vec<u8> {
        let mut tiff = if little {
            b"II".to_vec()
        } else {
            b"MM".to_vec()
        };
        let u16b = |v: u16| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let u32b = |v: u32| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        tiff.extend_from_slice(&u16b(42));
        tiff.extend_from_slice(&u32b(8));
        tiff.extend_from_slice(&u16b(1));
        tiff.extend_from_slice(&u16b(0x0112));
        tiff.extend_from_slice(&u16b(3));
        tiff.extend_from_slice(&u32b(1));
        tiff.extend_from_slice(&u16b(orientation));
        tiff.extend_from_slice(&[0, 0]);
        tiff.extend_from_slice(&u32b(0));
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let mut out = jpeg[..2].to_vec();
        out.extend_from_slice(&[0xff, 0xe1]);
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
        // The segments before the image, without their own EXIF (APP1).
        let mut i = 2;
        while jpeg[i] == 0xff && jpeg[i + 1] != 0xda {
            let len = usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
            if jpeg[i + 1] != 0xe1 {
                out.extend_from_slice(&jpeg[i..i + 2 + len]);
            }
            i += 2 + len;
        }
        out.extend_from_slice(&jpeg[i..]);
        out
    }

    fn convert_bytes(jpeg: &[u8]) -> (Header, Vec<[u8; 3]>) {
        let mut out = Vec::new();
        let header = convert(ZCursor::new(jpeg), &mut out).expect("converts");
        assert_eq!(out.len(), FILE_BYTES);
        assert_eq!(Header::parse(&out), Some(header));
        let px = out[HEADER_BYTES..HEADER_BYTES + PIXEL_BYTES]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| {
                let v = u16::from_le_bytes([b[0], b[1]]);
                let c = |v: u16, bits: u32| ((u32::from(v) * 255) / ((1 << bits) - 1)) as u8;
                [c(v >> 11, 5), c((v >> 5) & 63, 6), c(v & 31, 5)]
            })
            .collect();
        (header, px)
    }

    /// The upright picture's pixel at (`x`, `y`).
    fn at(h: &Header, px: &[[u8; 3]], x: usize, y: usize) -> [u8; 3] {
        let (w, ht) = (usize::from(h.width), usize::from(h.height));
        (0..w * ht)
            .find(|&i| upright(h.orientation, w, ht, i % w, i / w) == (x, y))
            .map(|i| px[i])
            .expect("every place filled")
    }

    fn reddish(c: [u8; 3]) -> bool {
        c[0] > 120 && c[2] < 60
    }
    fn bluish(c: [u8; 3]) -> bool {
        c[2] > 120 && c[0] < 60
    }

    #[test]
    fn fills_the_screen_cropped_and_shaded() {
        let (h, px) = convert_bytes(PATTERN);
        assert_eq!((h.width, h.height, h.orientation), (1280, 720, 1));
        // 96 × 64 is taller than 16:9: the band at the top is cut away,
        // left stays red and right blue.
        let left = at(&h, &px, 100, 360);
        let right = at(&h, &px, 1180, 360);
        assert!(reddish(left), "{left:?}");
        assert!(bluish(right), "{right:?}");
        // 96 × 64 → 96 × 54 from line 5: 3 of the band's 8 lines are left,
        // 40 rows of the screen.
        let white = |c: [u8; 3]| c.iter().all(|&v| v > 140);
        assert!(white(at(&h, &px, 640, 30)), "{:?}", at(&h, &px, 640, 30));
        assert!(!white(at(&h, &px, 640, 50)), "{:?}", at(&h, &px, 640, 50));
        // Shaded: full red comes out at about SHADE / 256.
        assert!(left[0] < 200, "{left:?}");
    }

    #[test]
    fn turns_by_the_exif_orientation() {
        for (o, red_at_top) in [(6, true), (8, false)] {
            for little in [true, false] {
                let (h, px) = convert_bytes(&with_orientation(PATTERN, o, little));
                assert_eq!((h.width, h.height, h.orientation), (720, 1280, o as u8));
                // Turned by 90°: the photo's left half (red) ends up at the
                // top (6: clockwise) or the bottom (8: counter-clockwise).
                let top = at(&h, &px, 640, 100);
                let bottom = at(&h, &px, 640, 620);
                if red_at_top {
                    assert!(reddish(top) && bluish(bottom), "{o}: {top:?} {bottom:?}");
                } else {
                    assert!(bluish(top) && reddish(bottom), "{o}: {top:?} {bottom:?}");
                }
            }
        }
        let (h, px) = convert_bytes(&with_orientation(PATTERN, 3, true));
        assert_eq!(h.orientation, 3);
        assert!(bluish(at(&h, &px, 100, 360)));
    }

    #[test]
    fn upright_maps_every_place_once() {
        for o in 1..=8 {
            let (w, h) = (6, 4);
            let mut seen = std::collections::HashSet::new();
            let (uw, uh) = if o >= 5 { (h, w) } else { (w, h) };
            for y in 0..h {
                for x in 0..w {
                    let (ux, uy) = upright(o, w, h, x, y);
                    assert!(ux < uw && uy < uh, "{o}");
                    assert!(seen.insert((ux, uy)), "{o}");
                    assert_eq!(stored_at(o, w, h, ux, uy), (x, y), "{o}");
                }
            }
        }
    }

    #[test]
    fn rejects_what_is_not_a_jpeg() {
        let mut out = Vec::new();
        assert!(matches!(
            convert(ZCursor::new(b"not a jpeg"), &mut out),
            Err(Error::Decode(_))
        ));
        assert!(Header::parse(b"WKBG").is_none());
    }

    #[test]
    fn makes_a_thumbnail_turned_as_the_picture() {
        let decode = |b: &[u8]| {
            let v = u16::from_le_bytes([b[0], b[1]]);
            [(v >> 11) as u8, ((v >> 5) & 63) as u8, (v & 31) as u8]
        };
        for (o, w, h) in [(1u16, THUMB_W, THUMB_H), (6, THUMB_H, THUMB_W)] {
            let mut out = Vec::new();
            let jpeg = if o == 1 {
                PATTERN.to_vec()
            } else {
                with_orientation(PATTERN, o, true)
            };
            convert(ZCursor::new(&jpeg), &mut out).unwrap();
            let thumb = &out[HEADER_BYTES + PIXEL_BYTES..];
            assert_eq!(thumb.len(), w * h * 2);
            // Upright: red on the left half (orientation 1), at the top
            // (6, turned clockwise); stored, that is the left half both
            // times.
            let at = |x: usize, y: usize| decode(&thumb[(y * w + x) * 2..]);
            let left = at(w / 8, h * 3 / 4);
            let right = at(w * 7 / 8, h * 3 / 4);
            assert!(left[0] > 12 && left[2] < 8, "{o}: {left:?}");
            assert!(right[2] > 12 && right[0] < 8, "{o}: {right:?}");
        }
    }

    #[test]
    fn asks_for_memory_first() {
        let mut out = Vec::new();
        let r = convert_within(ZCursor::new(PATTERN), &mut out, |need| {
            // The test image is 4:2:0, 96 px wide, not reduced: 6 MCUs of
            // Y (2 × 2 blocks), Cb and Cr (one block each), a byte each.
            assert_eq!(need, planes_memory(6 * (4 + 1 + 1) * 64));
            false
        });
        assert!(matches!(r, Err(Error::Memory(_))) && out.is_empty());
    }

    #[test]
    fn planes_and_bands_agree() {
        // The planes are averaged before the RGB conversion, the bands
        // after; the bands' chroma is interpolated, the planes' is not.
        // Shrunk 12 MP photos differ by at most one step (rounding), three
        // at hard colour edges. This pattern is enlarged 13 times: each of
        // its edge pixels is 13 on the screen (~5 % of them, up to 8 of
        // the 63 steps of green).
        let mut planes = Vec::new();
        let mut bands = Vec::new();
        convert_inner(ZCursor::new(PATTERN), &mut planes, |_| true, false).unwrap();
        convert_inner(ZCursor::new(PATTERN), &mut bands, |_| true, true).unwrap();
        assert_eq!(planes.len(), bands.len());
        let channels = |v: u16| [v >> 11, (v >> 5) & 63, v & 31];
        let mut differ = 0;
        let mut worst = 0;
        for (a, b) in planes
            .as_chunks::<2>()
            .0
            .iter()
            .zip(bands.as_chunks::<2>().0)
            .skip(HEADER_BYTES / 2)
        {
            let (a, b) = (
                channels(u16::from_le_bytes([a[0], a[1]])),
                channels(u16::from_le_bytes([b[0], b[1]])),
            );
            let d = a.iter().zip(&b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
            worst = worst.max(d);
            differ += usize::from(d > 1);
        }
        let pixels = planes.len() / 2;
        assert!(
            worst <= 10 && differ * 100 < pixels * 6,
            "{differ} of {pixels} pixels differ by more than 1, worst {worst}"
        );
    }

    /// A 2688 × 1792 JPEG (4:2:0) with a restart marker after every row of
    /// MCUs: left half red, right half blue, white along the top 300
    /// lines, green along the bottom 192.
    const LARGE: &[u8] = include_bytes!("../testdata/photo-2688x1792-rst.jpg");

    fn pixels(file: &[u8]) -> Vec<[u16; 3]> {
        file[HEADER_BYTES..HEADER_BYTES + PIXEL_BYTES]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| {
                let v = u16::from_le_bytes([b[0], b[1]]);
                [v >> 11, (v >> 5) & 63, v & 31]
            })
            .collect()
    }

    #[test]
    fn halves_and_skips_what_the_crop_leaves() {
        // Cropped to 2688 × 1512 from line 140, decoded at half size:
        // 1344 × 756 for 1280 × 720.
        let mut planes = Vec::new();
        let mut bands = Vec::new();
        convert_inner(ZCursor::new(LARGE), &mut planes, |_| true, false).unwrap();
        convert_inner(ZCursor::new(LARGE), &mut bands, |_| true, true).unwrap();
        assert_eq!(planes.len(), FILE_BYTES);
        let (p, b) = (pixels(&planes), pixels(&bands));
        let at = |x: usize, y: usize| p[y * WIDTH + x];
        let red = |c: [u16; 3]| c[0] > 15 && c[2] < 6;
        let blue = |c: [u16; 3]| c[2] > 15 && c[0] < 6;
        assert!(
            red(at(100, 360)) && blue(at(1180, 360)),
            "{:?} {:?}",
            at(100, 360),
            at(1180, 360)
        );
        // White down to line 300: output row (300 − 140) / 2.1 ≈ 76.
        let white = |c: [u16; 3]| c[0] > 15 && c[1] > 30 && c[2] > 15;
        assert!(white(at(640, 70)) && !white(at(640, 82)));
        // Green from line 1600: row ≈ 695.
        let green = |c: [u16; 3]| c[1] > 30 && c[0] < 6 && c[2] < 6;
        assert!(green(at(300, 700)) && !green(at(300, 690)));
        // As the full decode, but where an edge falls into a box differently
        // (whole half-size samples): a few rows and columns.
        let differ = p
            .iter()
            .zip(&b)
            .filter(|(x, y)| x.iter().zip(y.iter()).any(|(a, b)| a.abs_diff(*b) > 2))
            .count();
        assert!(differ < p.len() / 100, "{differ} pixels differ");
    }

    #[test]
    fn rows_above_the_crop_are_not_decoded() {
        // The first row of MCUs (above the crop) made undecodable (all one
        // bits, stuffed: JPEG never codes all ones): skipped at its restart
        // marker, it changes nothing; decoded, it would end the decoding.
        let sos = LARGE.windows(2).position(|w| w == [0xff, 0xda]).unwrap();
        let data = sos + 2 + usize::from(u16::from_be_bytes([LARGE[sos + 2], LARGE[sos + 3]]));
        let rst = data
            + LARGE[data..]
                .windows(2)
                .position(|w| w == [0xff, 0xd0])
                .unwrap();
        let mut garbled = LARGE.to_vec();
        for (i, b) in garbled[data..rst].iter_mut().enumerate() {
            *b = if i % 2 == 0 { 0xff } else { 0 };
        }
        let mut clean = Vec::new();
        let mut skipped = Vec::new();
        convert(ZCursor::new(LARGE), &mut clean).unwrap();
        convert(ZCursor::new(&garbled[..]), &mut skipped).unwrap();
        assert!(clean == skipped);
        // Below the crop nothing is read: the file may end there.
        let last = LARGE.len()
            - 2
            - LARGE
                .windows(2)
                .rev()
                .position(|w| w[0] == 0xff && (0xd0..=0xd7).contains(&w[1]))
                .unwrap();
        let cut = &LARGE[..last - 4000];
        let mut short = Vec::new();
        convert(ZCursor::new(cut), &mut short).unwrap();
        assert!(clean == short);
    }

    #[test]
    fn exif_without_orientation_is_upright() {
        assert_eq!(exif_orientation(b""), 1);
        assert_eq!(exif_orientation(b"Exif\0\0II*\0"), 1);
    }
}
