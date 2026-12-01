//! Every character the languages' texts use is in the fonts the pages draw
//! text with (the 30 and 40 px sizes): `build.rs` takes them from the same
//! files, so this checks that it does.

use std::path::Path;
use wakey_ui::font::{INTER_30, INTER_40};

/// Every string in `value`, with its path.
fn strings(value: &serde_json::Value, path: &str, out: &mut Vec<(String, String)>) {
    match value {
        serde_json::Value::String(s) => out.push((path.to_owned(), s.clone())),
        serde_json::Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                strings(v, &format!("{path}[{i}]"), out);
            }
        }
        serde_json::Value::Object(o) => {
            for (k, v) in o {
                strings(v, &format!("{path}.{k}"), out);
            }
        }
        _ => {}
    }
}

#[test]
fn the_fonts_have_every_character() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../wakey-core/lang");
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).expect("lang dir") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
        let mut out = Vec::new();
        strings(&value, "", &mut out);
        for (key, text) in out {
            for c in text.chars().filter(|c| !c.is_control()) {
                for (font, size) in [(&INTER_30, 30), (&INTER_40, 40)] {
                    assert!(
                        font.glyph(c).is_some(),
                        "{}: {key}: '{c}' is not in the {size} px font",
                        path.display()
                    );
                }
            }
        }
        checked += 1;
    }
    assert!(checked > 0, "no language files in {}", dir.display());
}
