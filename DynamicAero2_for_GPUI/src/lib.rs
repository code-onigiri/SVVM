//! DynamicAero2 theme data and GPUI palette helpers.
//!
//! This crate contains the reusable WPF Aero2 theme migration. Applications such as SVVM
//! depend on it; project editing and media processing live in the application crate.

pub mod controls;
pub mod text_input;
mod theme;

pub use theme::{Palette, ThemeKind, color_resource};
