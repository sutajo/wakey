//! Photos for the clock face's background: a JPEG (from AirDrop or the
//! card) is converted once into a picture that fills the screen, so that
//! showing it is a plain copy.
//!
//! [`convert`] decodes the JPEG a band of lines at a time (the vendored
//! `zune-jpeg`'s `decode_rows`: a 12 MP photo in a few hundred KB instead of
//! 36 MB), crops it to the screen's shape around its centre, shrinks it by
//! averaging the pixels each one covers, darkens it ([`SHADE`]: the clock's
//! white text stays readable on a bright sky) and writes RGB565 with a 4 × 4
//! ordered dither (a smooth sky would show bands otherwise).
//!
//! A thumbnail ([`THUMB_W`] × [`THUMB_H`] upright, the photo grid's tile)
//! follows the pixels in the same file, made from the same rows.
//!
//! The picture is stored as the JPEG stores it, not turned upright: turning
//! by 90° needs the whole picture in memory, which the conversion does not
//! have. The header says how to turn it ([`Header::orientation`], from the
//! EXIF data); [`upright`] gives each stored pixel's place on the screen, and
//! the device turns the picture while it loads it.

use std::io::{self, Write};
use zune_core::bytestream::ZByteReaderTrait;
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

/// Memory the conversion of a photo `width` pixels wide takes (bytes),
/// whatever its height: the decoder's buffers for one band of lines, which
/// grow with the vertical sampling `v_max` (lines per row of MCUs / 8).
/// Measured peaks at 4032 px with the thumbnail and a 32 KiB read buffer:
/// 449 KiB at 4:4:4, 1028 KiB at 4:2:0, 1776 KiB at 1 × 4 (the device's
/// reader buffers 64 KiB).
pub fn memory_needed(width: usize, v_max: usize) -> usize {
    let per_px = match v_max {
        0 | 1 => 120,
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
fn spans(start: usize, len: usize, n: usize) -> Vec<(usize, usize)> {
    (0..n)
        .map(|i| {
            let a = start + i * len / n;
            let b = (start + (i + 1) * len / n).max(a + 1);
            (a, b)
        })
        .collect()
}

/// 4 × 4 Bayer thresholds, in sixteenths of a step.
const BAYER: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// `v` (0–255 in sixteenths) to `bits` bits, dithered with threshold `t`
/// (0–15).
fn quantize(v: u32, bits: u32, t: i32) -> u16 {
    let max = (1u32 << bits) - 1;
    // v / 255 * max, in sixteenths, plus the threshold, then down.
    let scaled = (v * max / 255) as i32 + t;
    (scaled.max(0) as u32 / 16).min(max) as u16
}

/// The thumbnail, collected from the picture's rows as they are made:
/// each of its pixels averages the picture's pixels it covers.
struct Thumb {
    w: usize,
    /// The thumbnail column of each picture column, and the last picture
    /// row of each thumbnail row.
    col_of: Vec<usize>,
    row_end: Vec<usize>,
    acc: Vec<[u32; 4]>,
    ty: usize,
    /// RGB565, little-endian, as stored.
    pixels: Vec<u8>,
}

impl Thumb {
    fn new(orientation: u8, tw: usize, th: usize) -> Self {
        let (w, h) = thumb_size(orientation);
        let mut col_of = vec![0; tw];
        for (tx, (a, b)) in spans(0, tw, w).into_iter().enumerate() {
            col_of[a..b.min(tw)].fill(tx);
        }
        Self {
            w,
            col_of,
            row_end: spans(0, th, h).into_iter().map(|(_, b)| b - 1).collect(),
            acc: vec![[0; 4]; w],
            ty: 0,
            pixels: Vec::with_capacity(w * h * 2),
        }
    }

    /// Picture pixel `ox` of the row being made (sixteenths, shaded).
    fn add(&mut self, ox: usize, px: [u32; 3]) {
        let a = &mut self.acc[self.col_of[ox]];
        a[0] += px[0];
        a[1] += px[1];
        a[2] += px[2];
        a[3] += 1;
    }

    /// Picture row `oy` is made: a thumbnail row ends with it.
    fn row_done(&mut self, oy: usize) {
        if self.row_end.get(self.ty) != Some(&oy) {
            return;
        }
        for (tx, a) in self.acc.iter_mut().enumerate() {
            let n = a[3].max(1);
            let px = [a[0] / n, a[1] / n, a[2] / n];
            let t = BAYER[self.ty % 4][tx % 4];
            let v =
                quantize(px[0], 5, t) << 11 | quantize(px[1], 6, t) << 5 | quantize(px[2], 5, t);
            self.pixels.extend_from_slice(&v.to_le_bytes());
            *a = [0; 4];
        }
        self.ty += 1;
        debug_assert!(self.pixels.len() <= self.w * self.row_end.len() * 2);
    }
}

/// Converts the JPEG from `jpeg` into a picture (header and pixels) on
/// `out`. Reads the file once, a band at a time.
pub fn convert<R: ZByteReaderTrait, W: Write>(jpeg: R, out: &mut W) -> Result<Header, Error> {
    convert_within(jpeg, out, |_| true)
}

/// [`convert`], once `room` agrees to the memory it needs (bytes, known
/// from the header); otherwise [`Error::Memory`] before anything is
/// allocated or written. A device without spare memory fails an
/// allocation by stopping.
pub fn convert_within<R: ZByteReaderTrait, W: Write>(
    jpeg: R,
    out: &mut W,
    room: impl FnOnce(usize) -> bool,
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
    let need = memory_needed(sw, decoder.max_vertical_sample());
    if !room(need) {
        return Err(Error::Memory(need));
    }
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
    let cols = spans(cx, cw, tw);
    let rows = spans(cy, ch, th);

    let header = Header {
        width: tw as u16,
        height: th as u16,
        orientation,
    };
    out.write_all(&header.to_bytes())?;

    // Sums of the output row being collected.
    let mut acc = vec![[0u32; 3]; tw];
    let mut acc_lines = 0u32;
    let mut oy = 0usize;
    let mut y = 0usize;
    let mut line_out = vec![0u8; tw * 2];
    let mut write_error: Option<io::Error> = None;
    let line_bytes = sw * 3;
    let mut thumb = Thumb::new(orientation, tw, th);

    let mut emit = |acc: &mut [[u32; 3]], lines: u32, oy: usize| -> io::Result<()> {
        for (ox, (sum, &(a, b))) in acc.iter_mut().zip(&cols).enumerate() {
            let n = lines * (b - a) as u32;
            // Sixteenths of 0–255, shaded.
            let px = sum.map(|s| (s * 16 + n / 2) / n * SHADE / 256);
            thumb.add(ox, px);
            let t = BAYER[oy % 4][ox % 4];
            let v =
                quantize(px[0], 5, t) << 11 | quantize(px[1], 6, t) << 5 | quantize(px[2], 5, t);
            line_out[ox * 2..ox * 2 + 2].copy_from_slice(&v.to_le_bytes());
            *sum = [0; 3];
        }
        thumb.row_done(oy);
        out.write_all(&line_out)
    };

    let mut sink = |band: &[u8]| {
        if write_error.is_some() {
            return;
        }
        for line in band.chunks_exact(line_bytes) {
            if y >= sh || oy >= th {
                return;
            }
            // Every output row this line belongs to (more than one when
            // the photo is smaller than the screen).
            while oy < th {
                let (a, b) = rows[oy];
                if y < a {
                    break;
                }
                for (sum, &(x0, x1)) in acc.iter_mut().zip(&cols) {
                    for p in line[x0 * 3..x1 * 3].chunks_exact(3) {
                        sum[0] += u32::from(p[0]);
                        sum[1] += u32::from(p[1]);
                        sum[2] += u32::from(p[2]);
                    }
                }
                acc_lines += 1;
                if y + 1 < b {
                    break;
                }
                if let Err(e) = emit(&mut acc, acc_lines, oy) {
                    write_error = Some(e);
                    return;
                }
                acc_lines = 0;
                oy += 1;
            }
            y += 1;
        }
    };
    decoder
        .decode_rows(&mut sink)
        .map_err(|e| Error::Decode(format!("{e:?}")))?;
    if let Some(e) = write_error {
        return Err(Error::Write(e));
    }
    if oy < th {
        return Err(Error::Decode(format!("ends after {y} of {sh} lines")));
    }
    out.write_all(&thumb.pixels)?;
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
            .chunks_exact(2)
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
            // The test image is 4:2:0.
            assert_eq!(need, memory_needed(96, 2));
            false
        });
        assert!(matches!(r, Err(Error::Memory(_))) && out.is_empty());
    }

    #[test]
    fn exif_without_orientation_is_upright() {
        assert_eq!(exif_orientation(b""), 1);
        assert_eq!(exif_orientation(b"Exif\0\0II*\0"), 1);
    }
}
