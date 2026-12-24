//! Turns PDF pages into pictures.

use crate::{Result, images};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::font::{FallbackFontQuery, FontData, FontQuery};
use hayro::hayro_interpret::hayro_cmap::CidFamily;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use image::RgbImage;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};

pub const DAMAGED: &str = "This PDF is damaged and cannot be read.";
pub const LOCKED: &str = "This PDF is locked with a password. Remove the password first.";

/// No side of a picture gets longer than this. Wall-sized plans would fill the memory.
const MAX_SIDE: f32 = 16_000.0;

pub struct Pages {
    pdf: Pdf,
}

/// Remembers fonts and letters between pages. Every thread needs its own.
pub type Cache<'a> = RenderCache<'a>;

impl Pages {
    pub fn open(path: &Path) -> Result<Pages> {
        let bytes = images::read(path)?;
        let pdf = guarded(|| Pdf::new(bytes))?.map_err(|error| match error {
            LoadPdfError::Decryption(_) => LOCKED,
            LoadPdfError::Invalid => DAMAGED,
        })?;
        if pdf.pages().is_empty() {
            return Err(DAMAGED.to_owned());
        }
        Ok(Pages { pdf })
    }

    pub fn count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Width and height in points, 72 of which are an inch.
    pub fn size(&self, page: usize) -> (f32, f32) {
        self.pdf.pages()[page].render_dimensions()
    }

    /// Draws a page. A scale of 1 makes one pixel per point.
    pub fn draw<'a>(&'a self, page: usize, scale: f32, cache: &Cache<'a>) -> Result<RgbImage> {
        let (width, height) = self.size(page);
        // At least one pixel in each direction, and a bit more so that rounding cannot make it zero.
        let scale = scale
            .min(MAX_SIDE / width.max(height))
            .max(1.01 / width.min(height));
        let settings = PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        };
        let page = &self.pdf.pages()[page];
        guarded(|| {
            let picture = hayro::render(
                page,
                cache,
                &SETTINGS,
                &RenderSettings::default(),
                &settings,
            );
            let (width, height) = (picture.width() as u32, picture.height() as u32);
            let colors = picture
                .data_as_u8_slice()
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]]);
            RgbImage::from_raw(width, height, colors.collect()).ok_or_else(|| DAMAGED.to_owned())
        })?
    }

    /// Draws a page to fit into a square with sides of `side` pixels.
    pub fn draw_small(&self, page: usize, side: f32) -> Result<RgbImage> {
        let (width, height) = self.size(page);
        self.draw(page, side / width.max(height), &Cache::new())
    }
}

/// Broken files can surprise the PDF reader. That must not take the app down.
fn guarded<T>(work: impl FnOnce() -> T) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|_| DAMAGED.to_owned())
}

static SETTINGS: LazyLock<InterpreterSettings> = LazyLock::new(|| {
    let default = InterpreterSettings::default();
    let built_in = default.font_resolver.clone();
    InterpreterSettings {
        font_resolver: Arc::new(move |query| match query {
            FontQuery::Fallback(wanted) => asian_font(wanted).or_else(|| built_in(query)),
            _ => built_in(query),
        }),
        ..default
    }
});

/// PDFs with Chinese, Japanese or Korean text often rely on the fonts of the computer.
fn asian_font(wanted: &FallbackFontQuery) -> Option<(FontData, u32)> {
    let family = &wanted.character_collection.as_ref()?.family;
    let files: &[&str] = match (family, wanted.is_bold, wanted.is_serif) {
        (CidFamily::AdobeCNS1, true, _) => &["msjhbd.ttc", "msjh.ttc"],
        (CidFamily::AdobeCNS1, _, true) => &["mingliu.ttc", "msjh.ttc"],
        (CidFamily::AdobeCNS1, ..) => &["msjh.ttc"],
        (CidFamily::AdobeGB1, true, _) => &["msyhbd.ttc", "msyh.ttc"],
        (CidFamily::AdobeGB1, _, true) => &["simsun.ttc", "msyh.ttc"],
        (CidFamily::AdobeGB1, ..) => &["msyh.ttc"],
        (CidFamily::AdobeJapan1, true, _) => &["YuGothB.ttc", "msgothic.ttc"],
        (CidFamily::AdobeJapan1, _, true) => &["yumin.ttf", "YuGothM.ttc", "msgothic.ttc"],
        (CidFamily::AdobeJapan1, ..) => &["YuGothM.ttc", "msgothic.ttc"],
        (CidFamily::AdobeKorea1, true, _) => &["malgunbd.ttf", "malgun.ttf"],
        (CidFamily::AdobeKorea1, ..) => &["malgun.ttf"],
        _ => return None,
    };
    files
        .iter()
        .find_map(|file| windows_font(file))
        .map(|data| (Arc::new(data) as FontData, 0))
}

/// Reads a font that comes with Windows. The window and all PDFs share it, so it is never freed.
pub fn windows_font(file: &'static str) -> Option<&'static [u8]> {
    type Fonts = HashMap<&'static str, Option<&'static [u8]>>;
    static FONTS: LazyLock<Mutex<Fonts>> = LazyLock::new(Mutex::default);
    let mut fonts = FONTS.lock().unwrap();
    *fonts.entry(file).or_insert_with(|| {
        let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        let bytes = std::fs::read(Path::new(&windows).join("Fonts").join(file)).ok()?;
        Some(bytes.leak())
    })
}
