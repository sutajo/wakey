//! `config.json` cannot be read: the clock stops on this page with the
//! parser's message (`wakey.slint`'s `Page.config-error`).

use crate::color::Color;
use crate::font::{INTER_30, INTER_40};
use crate::theme::{BACKGROUND, TEXT, TEXT_DIM};
use buoyant::view::prelude::*;

/// What the page says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigError {
    /// "config.json is invalid", in the language.
    pub title: String,
    /// The parser's message.
    pub error: String,
    /// What to do about it, in the language.
    pub help: String,
}

/// The texts' left edge and width.
const X: i32 = 80;
const WIDTH: u32 = crate::scene::WIDTH - 2 * X as u32;

/// The page: the title, the parser's message and the help, word-wrapped.
pub fn view(s: &ConfigError) -> impl View<Color, ConfigError> + use<> {
    let text = |t: String, font, color, y: i32| {
        Text::new(t, font)
            .multiline_text_alignment(HorizontalTextAlignment::Leading)
            .foreground_color(color)
            .frame()
            .with_width(WIDTH)
            .with_horizontal_alignment(HorizontalAlignment::Leading)
            .offset(X, y)
    };
    ZStack::new((
        Rectangle.foreground_color(BACKGROUND),
        text(s.title.clone(), &INTER_40, TEXT, 120),
        text(s.error.clone(), &INTER_30, TEXT_DIM, 220),
        text(s.help.clone(), &INTER_30, TEXT, 520),
    ))
    .with_alignment(Alignment::TopLeading)
}
