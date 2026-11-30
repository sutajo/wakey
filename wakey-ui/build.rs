//! Pre-renders Inter Medium's glyphs at the sizes the screen uses into
//! 8-bit coverage maps (`$OUT_DIR/<name>.alpha`) and a glyph table per size
//! (`$OUT_DIR/fonts.rs`, `include!`d by `src/font.rs`). Drawing then only
//! blends rows of coverage: no font file and no rasterizer on the device.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::{env, fs};

/// One pre-rendered size: its `static`'s name, pixel size and characters.
struct Size {
    name: &'static str,
    px: u16,
    chars: String,
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let ttf = manifest.join("../firmware/ui/fonts/Inter-24pt-Medium.ttf");
    println!("cargo:rerun-if-changed={}", ttf.display());
    let bytes = fs::read(&ttf).unwrap_or_else(|e| panic!("{}: {e}", ttf.display()));
    let font =
        fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).expect("Inter Medium");

    let ascii: String = (' '..='~').collect();
    let sizes = [
        Size {
            name: "INTER_40",
            px: 40,
            chars: ascii,
        },
        Size {
            name: "INTER_280",
            px: 280,
            chars: "0123456789:- ".into(),
        },
    ];

    let out = PathBuf::from(env::var("OUT_DIR").expect("out dir"));
    let mut code = String::new();
    for size in sizes {
        let px = f32::from(size.px);
        let lines = font
            .horizontal_line_metrics(px)
            .expect("horizontal metrics");
        let ascent = lines.ascent.round() as i32;
        let descent = lines.descent.round() as i32;
        let line_gap = lines.line_gap.round() as i32;
        let mut chars: Vec<char> = size.chars.chars().collect();
        chars.sort_unstable();
        chars.dedup();

        let mut coverage = Vec::new();
        let mut table = String::new();
        for ch in chars {
            let (m, bitmap) = font.rasterize(ch, px);
            // fontdue: `ymin` is the bitmap's bottom relative to the
            // baseline (y up); the line's baseline is `ascent` below its top.
            let top = ascent - (m.ymin + m.height as i32);
            write!(
                table,
                "GlyphInfo {{ ch: {ch:?}, advance: {}, left: {}, top: {top}, width: {}, height: {}, offset: {} }},",
                m.advance_width.round() as u32,
                m.xmin,
                m.width,
                m.height,
                coverage.len(),
            )
            .expect("write");
            coverage.extend_from_slice(&bitmap);
        }
        let file = format!("{}.alpha", size.name.to_lowercase());
        fs::write(out.join(&file), &coverage).expect("write coverage");
        writeln!(
            code,
            "/// Inter Medium at {px} px.\npub static {name}: PrerenderedFont = PrerenderedFont {{ px: {px}, ascent: {ascent}, descent: {descent}, line_gap: {line_gap}, glyphs: &[{table}], coverage: include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{file}\")) }};",
            px = size.px,
            name = size.name,
        )
        .expect("write");
    }
    fs::write(out.join("fonts.rs"), code).expect("write fonts.rs");
}
