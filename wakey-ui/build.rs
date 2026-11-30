//! Pre-renders Inter Medium's glyphs at the sizes the screen uses into
//! 8-bit coverage maps (`$OUT_DIR/<name>.alpha`) and a glyph table per size
//! (`$OUT_DIR/fonts.rs`, `include!`d by `src/font.rs`). Drawing then only
//! blends rows of coverage: no font file and no rasterizer on the device.
//!
//! The text sizes (30 and 40 px) get ASCII, every character of the
//! languages' texts (`wakey-core/lang/*.json`) and [`EXTRA`] for what
//! comes from outside (names, track titles); the number sizes what numbers
//! need. A character missing from a size draws as nothing.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Characters for names, file names and track titles: accented letters of
/// the Latin alphabets, typographic quotes and dashes (the glyph list
/// `firmware/ui/wakey.slint` had for Slint).
const EXTRA: &str =
    "ÄÖÜäöüßéèàç…·×–„“’‘‚”—«»‹›¡¿ÀÁÂÃÅÆÇÈÉÊËÌÍÎÏÑÒÓÔÕØÙÚÛÝàáâãåæêëìíîïñòóôõøùúûýÿœŒšŠžŽłŁ→";

/// One pre-rendered size: its `static`'s name, pixel size and characters.
struct Size {
    name: &'static str,
    px: u16,
    chars: String,
}

/// Every character in the strings of the JSON files in `dir`.
fn language_chars(dir: &Path) -> String {
    fn walk(v: &serde_json::Value, out: &mut String) {
        match v {
            serde_json::Value::String(s) => out.push_str(s),
            serde_json::Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            serde_json::Value::Object(o) => o.values().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut out = String::new();
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    for path in files {
        println!("cargo:rerun-if-changed={}", path.display());
        let text = fs::read_to_string(&path).expect("language file");
        let value: serde_json::Value =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        walk(&value, &mut out);
    }
    out
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let ttf = manifest.join("../firmware/ui/fonts/Inter-24pt-Medium.ttf");
    println!("cargo:rerun-if-changed={}", ttf.display());
    let bytes = fs::read(&ttf).unwrap_or_else(|e| panic!("{}: {e}", ttf.display()));
    let font =
        fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).expect("Inter Medium");

    let ascii: String = (' '..='~').collect();
    let text = format!(
        "{ascii}{EXTRA}{}",
        language_chars(&manifest.join("../wakey-core/lang"))
    );
    let sizes = [
        Size {
            name: "INTER_30",
            px: 30,
            chars: text.clone(),
        },
        Size {
            name: "INTER_40",
            px: 40,
            chars: text,
        },
        Size {
            name: "INTER_64",
            px: 64,
            chars: ascii.clone(),
        },
        Size {
            name: "INTER_72",
            px: 72,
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
