//! The UI layer: the pages (buoyant, `wakey-ui`) on the display, touch
//! input, timers and the list layer.
//!
//! The panel is portrait (720×1280); the UI is landscape (1280×720).
//! Rendering rotates on the way, with no extra pass: a landscape pixel
//! `(x, y)` lands at panel column `y`, row `1279 - x` (the PPA rotates
//! 90° counter-clockwise). The landscape top edge is the panel's left edge.
//!
//! - [`screen`]: what the render loop needs of what it shows
//!   ([`screen::Screen`], [`screen::Offscreen`]).
//! - [`buoyant`]: a page on buoyant (`wakey-ui`) as a [`screen::Screen`],
//!   and a view drawn offscreen (a list's rows).
//! - [`timer`]: the app's timers, run between frames.
//! - [`render_loop`]: the frame loop and the [`render_loop::FrameHook`]
//!   extension point.
//! - [`list_layer`]: a scrolling list composed by DMA (a `FrameHook`).
//! - [`input`]: touch polling → landscape pointer events.
//! - [`transition`]: page changes as slides, composed by the 2D-DMA.
//! - [`backdrop`]: a picture behind the UI (the clock face's photo), in
//!   the list layer's ring while no list needs it.
//! - [`dim`]: darkening every pixel for the night (with the lowest
//!   backlight).
//! - [`power`]: the display asleep or awake (requests, carried out by the
//!   render loop).
//! - [`stats`]: frame statistics; `trace`: a per-frame log for performance
//!   work (feature `ui-bench`).

pub mod backdrop;
pub mod buoyant;
pub mod dim;
pub mod input;
pub mod list_layer;
pub mod power;
pub mod render_loop;
pub mod screen;
pub mod stats;
pub mod timer;
#[cfg(feature = "ui-bench")]
pub mod trace;
pub mod transition;

use crate::display;

/// Landscape UI width, pixels.
pub const UI_WIDTH: u32 = display::HEIGHT as u32;
/// Landscape UI height, pixels.
pub const UI_HEIGHT: u32 = display::WIDTH as u32;
