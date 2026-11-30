//! Text measured with the pre-rendered fonts: what Slint's `Text` did with
//! `overflow: elide` and `preferred-width`, and the pages' size fallback.

use crate::font::PrerenderedFont;
use std::borrow::Cow;

/// The ellipsis Slint ends an elided text with.
pub const ELLIPSIS: char = '…';

/// `text` as it fits in `width` px on one line: whole if it fits, else as
/// many characters as fit with "…" after them (Slint's `overflow: elide`).
pub fn elide<'a>(font: &PrerenderedFont, text: &'a str, width: u32) -> Cow<'a, str> {
    if font.width(text) <= width {
        return Cow::Borrowed(text);
    }
    let room = width.saturating_sub(font.advance_of(ELLIPSIS));
    let mut used = 0;
    let mut end = 0;
    for (i, c) in text.char_indices() {
        let w = font.advance_of(c);
        if used + w > room {
            break;
        }
        used += w;
        end = i + c.len_utf8();
    }
    let mut out = String::with_capacity(end + ELLIPSIS.len_utf8());
    out.push_str(text[..end].trim_end());
    out.push(ELLIPSIS);
    Cow::Owned(out)
}

/// The first of `fonts` (largest first) at which `text` fits in `width`, or
/// the last (the settings' values: 40 px, else 30 px, then elided).
pub fn fitting<'f>(fonts: &[&'f PrerenderedFont], text: &str, width: u32) -> &'f PrerenderedFont {
    fonts
        .iter()
        .find(|f| f.width(text) <= width)
        .or(fonts.last())
        .copied()
        .expect("at least one font")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::{INTER_30, INTER_40};

    #[test]
    fn short_text_stays() {
        assert_eq!(elide(&INTER_40, "Wake", 400), "Wake");
    }

    #[test]
    fn long_text_ends_in_an_ellipsis_within_the_width() {
        let text = "A very long alarm name that does not fit";
        let e = elide(&INTER_40, text, 300);
        assert!(e.ends_with(ELLIPSIS));
        assert!(INTER_40.width(&e) <= 300, "{e}: {}", INTER_40.width(&e));
        assert!(text.starts_with(e.trim_end_matches(ELLIPSIS)));
    }

    #[test]
    fn falls_back_to_the_smaller_size() {
        let text = "a value of some length";
        let w = INTER_40.width(text) - 1;
        assert_eq!(fitting(&[&INTER_40, &INTER_30], text, w).px, 30);
        assert_eq!(fitting(&[&INTER_40, &INTER_30], text, w + 1).px, 40);
    }
}
