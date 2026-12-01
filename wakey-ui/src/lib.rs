//! The Tab5 alarm clock's screen on buoyant.
//!
//! buoyant lays the views out, animates them and routes touches; this crate
//! draws. A frame is recorded ([`recorder::Recorder`], buoyant's render
//! target) into a [`recorder::DisplayList`]; comparing it with the previous
//! frame's gives the changed areas ([`damage`]); [`raster`] draws those
//! line by line into RGB565, the way the firmware hands lines to the PPA.
//!
//! No ESP dependencies: tested on the host, used by the firmware.

pub mod boxed;
pub mod color;
pub mod controls;
pub mod custom;
pub mod damage;
pub mod font;
pub mod gradient;
pub mod icon;
pub mod label;
pub mod pages;
pub mod picture;
pub mod pointer;
pub mod raster;
pub mod recorder;
pub mod roll;
pub mod scene;
pub mod spike;
pub mod text;
pub mod theme;
pub mod wheel;
pub mod widgets;

/// The framework the views are built with, for the firmware.
pub use buoyant;
pub use color::Color;
pub use recorder::{DisplayList, Recorder, Rect};
