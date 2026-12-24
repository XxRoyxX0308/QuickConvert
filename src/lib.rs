//! QuickConvert, simple PDF and image tools.
//!
//! - `tool`: the seven tools
//! - `job`: runs a tool on files, with progress and cancelling
//! - `pdf`: taking pages out of PDFs and putting them into new ones
//! - `compress`: making PDFs smaller
//! - `render`: PDF pages -> pictures
//! - `images`, `output`: reading pictures, and saving results
//! - `app`: the window, made of `files` (the list of files), `editor` (the pages of a PDF) and
//!   `drawings` (the pictures on the tool cards), with looks in `theme`

pub mod app;
pub mod compress;
pub mod drawings;
pub mod editor;
pub mod files;
pub mod images;
pub mod job;
pub mod output;
pub mod pdf;
pub mod render;
pub mod theme;
pub mod tool;

/// Errors are sentences that can be shown as they are.
pub type Result<T> = std::result::Result<T, String>;
