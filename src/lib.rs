//! QuickConvert, simple PDF and image tools.
//!
//! - `tool`: the eight tools
//! - `job`: runs a tool on files, with progress and cancelling
//! - `pdf`: taking pages out of PDFs and putting them into new ones
//! - `marks`, `letters`: drawings, pictures and text that people put on pages
//! - `compress`: making PDFs smaller
//! - `render`: PDF pages -> pictures
//! - `images`, `output`: reading pictures, and saving results
//! - `app`: the window, made of `files` (the list of files), `editor` (the main tool, with `canvas`
//!   and its `palette` to draw on a page) and `splitter`. The last two show `sheets` in a `grid`.
//!   The pictures are in `drawings`, and the looks in `theme`.

pub mod app;
pub mod canvas;
pub mod compress;
pub mod drawings;
pub mod editor;
pub mod files;
pub mod grid;
pub mod images;
pub mod job;
pub mod letters;
pub mod marks;
pub mod output;
pub mod palette;
pub mod pdf;
pub mod render;
pub mod sheets;
pub mod splitter;
pub mod theme;
pub mod tool;

/// Errors are sentences that can be shown as they are.
pub type Result<T> = std::result::Result<T, String>;
