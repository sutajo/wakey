//! Pre-renders Inter Medium's glyphs at the sizes the screen uses into
//! 8-bit coverage maps (`$OUT_DIR/<name>.alpha`) and a glyph table per size
//! (`$OUT_DIR/fonts.rs`, `include!`d by `src/font.rs`). Drawing then only
//! blends rows of coverage: no font file and no rasterizer on the device.
//! Glyphs, advances and line metrics are made as Slint made its embedded
//! ones (same rasterizer, same rounding), so text sits where it did.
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
    let font = swash::FontRef::from_index(&bytes, 0).expect("Inter Medium");
    // The full Inter Medium for what the subset above lacks (typographic
    // quotes and dashes, Latin Extended-A): Slint took such glyphs from a
    // system font of the machine that built it; this one is the same on
    // every machine.
    let fallback_ttf = manifest.join("fonts/Inter-Medium.ttf");
    println!("cargo:rerun-if-changed={}", fallback_ttf.display());
    let fallback_bytes =
        fs::read(&fallback_ttf).unwrap_or_else(|e| panic!("{}: {e}", fallback_ttf.display()));
    let fallback = swash::FontRef::from_index(&fallback_bytes, 0).expect("Inter Medium (full)");
    // The vertical metrics as Slint reads them (`i-slint-compiler`'s
    // `embed_glyphs`: skrifa, unscaled).
    let metrics = {
        use skrifa::MetadataProvider as _;
        let font = skrifa::FontRef::from_index(&bytes, 0).expect("Inter Medium");
        font.metrics(
            skrifa::instance::Size::unscaled(),
            skrifa::instance::LocationRef::default(),
        )
    };
    let upem = f32::from(metrics.units_per_em);
    let mut contexts = [
        swash::scale::ScaleContext::new(),
        swash::scale::ScaleContext::new(),
    ];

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
        // Slint's `PixelFont` metrics: each truncated to whole pixels on
        // its own; the line is `height` high (put in the line gap).
        let ascent = (px * metrics.ascent / upem) as i32;
        let descent = (px * metrics.descent / upem) as i32;
        let height = (px * (metrics.ascent - metrics.descent) / upem) as i32;
        let line_gap = height - (ascent - descent);
        let [main_context, fallback_context] = &mut contexts;
        let mut scalers = [
            main_context.builder(font).size(px).build(),
            fallback_context.builder(fallback).size(px).build(),
        ];
        let mut chars: Vec<char> = size.chars.chars().collect();
        chars.sort_unstable();
        chars.dedup();

        let mut coverage = Vec::new();
        let mut table = String::new();
        for ch in chars {
            // As Slint embeds a glyph (`embed_alpha_map_glyphs`): swash's
            // outline as an alpha map, placed in whole pixels; the advance in
            // 1/64 px, truncated.
            // The subset's glyph, else the fallback's (its own advance and
            // placement, as Slint used a fallback font's).
            let Some((which, f, id)) = [font, fallback]
                .into_iter()
                .enumerate()
                .map(|(i, f)| (i, f, f.charmap().map(ch)))
                .find(|(_, _, id)| *id != 0)
            else {
                println!("cargo:warning=no glyph for {ch:?} (U+{:04X})", ch as u32);
                continue;
            };
            let scale = px / f32::from(f.metrics(&[]).units_per_em);
            let advance64 = (f.glyph_metrics(&[]).advance_width(id) * scale * 64.0) as i64;
            let image = swash::scale::Render::new(&[swash::scale::Source::Outline])
                .format(swash::zeno::Format::Alpha)
                .render(&mut scalers[which], id);
            let (left, top, width, height, data) = match image {
                Some(i) => {
                    let p = i.placement;
                    (p.left, p.top, p.width, p.height, i.data)
                }
                None => (0, 0, 0, 0, Vec::new()),
            };
            // `top` is the bitmap's top above the baseline; the line's
            // baseline is `ascent` below its top.
            write!(
                table,
                "GlyphInfo {{ ch: {ch:?}, advance64: {advance64}, left: {left}, top: {}, width: {width}, height: {height}, offset: {} }},",
                ascent - top,
                coverage.len(),
            )
            .expect("write");
            coverage.extend_from_slice(&data);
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

    icons(&out);
}

/// The icons: a 24 × 24 viewbox each, SVG path data, and whether the
/// shape is filled (else stroked). As `theme.slint`'s `Icon` had them; the
/// names are `src/icon.rs`'s `IconKind`.
const ICONS: &[(&str, &str, bool)] = &[
    ("Back", "M 15 4 L 7 12 L 15 20", false),
    ("Forward", "M 9 4 L 17 12 L 9 20", false),
    ("Check", "M 4 12.5 L 9.5 18 L 20 6", false),
    ("Play", "M 6 3 L 21 12 L 6 21 Z", true),
    ("Stop", "M 5 5 L 19 5 L 19 19 L 5 19 Z", true),
    (
        "Shuffle",
        "M 3 7 L 8 7 C 13 7 11 17 16 17 L 21 17 M 18 14 L 21 17 L 18 20 M 3 17 L 8 17 C 10 17 11 15.5 11.6 14 M 13.5 10 C 14 8.5 15 7 16 7 L 21 7 M 18 4 L 21 7 L 18 10",
        false,
    ),
    (
        "Backspace",
        "M 9 5 L 21 5 L 21 19 L 9 19 L 2 12 Z M 12 9 L 18 15 M 18 9 L 12 15",
        false,
    ),
    (
        "Shift",
        "M 12 3 L 21 12 L 16 12 L 16 20 L 8 20 L 8 12 L 3 12 Z",
        false,
    ),
    ("Plus", "M 12 4 L 12 20 M 4 12 L 20 12", false),
    ("FadeIn", "M 3 19 L 14 6 L 21 6", false),
    (
        "Alarm",
        "M 12 5 A 8 8 0 1 1 11.99 5 Z M 12 9 L 12 13 L 15 15 M 2.5 6.5 L 6.5 2.5 M 21.5 6.5 L 17.5 2.5 M 6.5 19.5 L 5 21.5 M 17.5 19.5 L 19 21.5",
        false,
    ),
    (
        "NoSpeaker",
        "M 3 9 L 7 9 L 12 5 L 12 19 L 7 15 L 3 15 Z M 16 9.5 L 21 14.5 M 21 9.5 L 16 14.5",
        false,
    ),
    (
        "NoNetwork",
        "M 2 9.5 A 15 15 0 0 1 22 9.5 M 5.5 13 A 10 10 0 0 1 18.5 13 M 9 16.5 A 5 5 0 0 1 15 16.5 M 12 20 L 12 20.2 M 3 3 L 21 21",
        false,
    ),
    ("Cross", "M 5 5 L 19 19 M 19 5 L 5 19", false),
    (
        "Trash",
        "M 4 7 L 20 7 M 9 7 L 9 4 L 15 4 L 15 7 M 6 7 L 7 20 L 17 20 L 18 7 M 10 11 L 10 16 M 14 11 L 14 16",
        false,
    ),
    (
        "Photo",
        "M 3 5 L 21 5 L 21 19 L 3 19 Z M 3 17 L 9 11 L 13 15 L 16 12 L 21 17 M 17.5 8.5 A 1.5 1.5 0 1 1 17.49 8.4",
        false,
    ),
    (
        "Settings",
        "M 10.25 4.40 L 10.54 1.60 L 13.46 1.60 L 13.75 4.40 A 7.8 7.8 0 0 1 16.13 5.39 L 18.32 3.61 L 20.39 5.68 L 18.61 7.87 A 7.8 7.8 0 0 1 19.60 10.25 L 22.40 10.54 L 22.40 13.46 L 19.60 13.75 A 7.8 7.8 0 0 1 18.61 16.13 L 20.39 18.32 L 18.32 20.39 L 16.13 18.61 A 7.8 7.8 0 0 1 13.75 19.60 L 13.46 22.40 L 10.54 22.40 L 10.25 19.60 A 7.8 7.8 0 0 1 7.87 18.61 L 5.68 20.39 L 3.61 18.32 L 5.39 16.13 A 7.8 7.8 0 0 1 4.40 13.75 L 1.60 13.46 L 1.60 10.54 L 4.40 10.25 A 7.8 7.8 0 0 1 5.39 7.87 L 3.61 5.68 L 5.68 3.61 L 7.87 5.39 A 7.8 7.8 0 0 1 10.25 4.40 Z M 15.5 12 A 3.5 3.5 0 1 1 15.49 11.9 Z",
        false,
    ),
];

/// The icons pre-rendered: (kind, or "*" for all; size px; stroke weight
/// × 10). The views ask for one by kind, size and weight; these are the
/// combinations `firmware/ui` draws.
const ICON_RENDERS: &[(&str, u32, u32)] = &[
    ("*", 30, 32),
    ("*", 32, 32),
    ("*", 36, 32),
    ("*", 40, 32),
    ("*", 44, 32),
    ("*", 56, 32),
    // The sound list's tick.
    ("Check", 64, 45),
];

/// Icons Slint draws half a pixel off the whole pixels (a centred layout
/// with an odd space left): (kind, or "*"; size; weight × 10; the shift
/// in half pixels, x and y). Its path is drawn there, its geometry rounded.
const ICON_SHIFTED: &[(&str, u32, u32, i8, i8)] = &[
    // A button's icon when the space beside its content is odd.
    ("*", 36, 32, -1, 0),
    // A photo being prepared, in a grid tile (159 px high).
    ("Photo", 56, 32, 0, -1),
];

/// An icon's coverage, `size × size`: the viewbox fitted into the size less
/// the stroke weight, half a weight in from the edges, stroked with butt
/// caps and mitred joins (limit 4) or filled non-zero: as Slint's `Path`
/// with `fit` (`i-slint-core` `fitted_path_events`) and zeno, which its
/// renderer drew paths with.
fn icon_mask(path: &str, filled: bool, size: u32, weight: f32, shift: (f32, f32)) -> Vec<u8> {
    use lyon_path::Event;
    use zeno::{Cap, Command, Fill, Join, Mask, Stroke, Style, Vector};
    let scale = (size as f32 - weight).max(0.0) / 24.0;
    let off = weight / 2.0;
    // The offset as Slint's renderer has it: half the stroke plus where the
    // layout put the icon off the whole pixels, added to each point at once.
    let (off_x, off_y) = (off + shift.0, off + shift.1);
    let map = |p: lyon_path::math::Point| Vector::new(p.x * scale + off_x, p.y * scale + off_y);
    // Parsed as `i-slint-core`'s `PathData::Commands`, then turned into
    // zeno's commands as Slint's renderer does (`path.rs`).
    let mut builder = lyon_path::Path::builder();
    lyon_extra::parser::PathParser::new()
        .parse(
            &lyon_extra::parser::ParserOptions::DEFAULT,
            &mut lyon_extra::parser::Source::new(path.chars()),
            &mut builder,
        )
        .expect("icon path");
    let mut commands = Vec::new();
    for event in &builder.build() {
        match event {
            Event::Begin { at } => commands.push(Command::MoveTo(map(at))),
            Event::Line { to, .. } => commands.push(Command::LineTo(map(to))),
            Event::Quadratic { ctrl, to, .. } => {
                commands.push(Command::QuadTo(map(ctrl), map(to)));
            }
            Event::Cubic {
                ctrl1, ctrl2, to, ..
            } => commands.push(Command::CurveTo(map(ctrl1), map(ctrl2), map(to))),
            Event::End { close, .. } => {
                if close {
                    commands.push(Command::Close);
                }
            }
        }
    }
    let style = if filled {
        Style::Fill(Fill::NonZero)
    } else {
        let mut stroke = Stroke::new(weight);
        stroke.cap(Cap::Butt).join(Join::Miter).miter_limit(4.0);
        Style::Stroke(stroke)
    };
    let mut mask = vec![0u8; (size * size) as usize];
    Mask::new(&commands[..])
        .size(size, size)
        .style(style)
        .render_into(&mut mask, None);
    mask
}

/// Writes `$OUT_DIR/icons.alpha` and `$OUT_DIR/icons.rs` (`ICON_MAPS`).
fn icons(out: &Path) {
    let mut coverage = Vec::new();
    let mut table = String::new();
    let renders = ICON_RENDERS
        .iter()
        .map(|&(only, size, weight)| (only, size, weight, 0, 0))
        .chain(ICON_SHIFTED.iter().copied());
    for (only, size, weight_x10, half_x, half_y) in renders {
        for &(kind, path, filled) in ICONS.iter().filter(|(k, _, _)| only == "*" || *k == only) {
            let offset = coverage.len();
            let shift = (f32::from(half_x) / 2.0, f32::from(half_y) / 2.0);
            coverage.extend(icon_mask(
                path,
                filled,
                size,
                weight_x10 as f32 / 10.0,
                shift,
            ));
            writeln!(
                table,
                "    IconMap {{ kind: IconKind::{kind}, size: {size}, weight_x10: {weight_x10}, shift: ({half_x}, {half_y}), offset: {offset} }},"
            )
            .expect("write");
        }
    }
    fs::write(out.join("icons.alpha"), &coverage).expect("write icons");
    fs::write(
        out.join("icons.rs"),
        format!(
            "/// Every pre-rendered icon.\npub static ICON_MAPS: &[IconMap] = &[\n{table}];\n/// Their coverage maps.\npub static ICON_COVERAGE: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/icons.alpha\"));\n"
        ),
    )
    .expect("write icons.rs");
}
