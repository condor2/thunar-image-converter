// SPDX-License-Identifier: GPL-3.0-or-later
//! Thunar Image Converter: batch resize, rotate and convert images from the
//! Xfce Thunar context menu, powered by ImageMagick and `jpegtran`.

pub mod cli;
pub mod fsutil;
pub mod i18n;
pub mod jpeg;
pub mod magick;
pub mod plan;
pub mod runner;
pub mod scan;
pub mod settings;
pub mod uca;
pub mod ui;

pub const APP_NAME: &str = "thunar-image-converter";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_ID: &str = "io.github.condor2.ThunarImageConverter";
