//! Reading and writing pictures.

use crate::Result;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader};
use jpeg_encoder::{ColorType, SamplingFactor};
use std::io::Cursor;
use std::path::Path;

/// JPG quality for pictures that people keep. Differences to the original cannot be seen.
pub const GOOD_QUALITY: u8 = 92;

const BROKEN: &str = "This image cannot be read. It may be damaged.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Jpg,
    Png,
}

impl Format {
    pub fn ending(self) -> &'static str {
        match self {
            Format::Jpg => "jpg",
            Format::Png => "png",
        }
    }

    pub fn matches(self, path: &Path) -> bool {
        let ending = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        match self {
            Format::Jpg => matches!(ending.as_str(), "jpg" | "jpeg" | "jfif"),
            Format::Png => ending == "png",
        }
    }
}

/// A picture with 8 bits per channel: gray or color, each with or without transparency.
pub struct Picture {
    pub image: DynamicImage,
    /// Exact meaning of the colors. Phones use it for more vivid ones.
    pub profile: Option<Vec<u8>>,
    /// How to turn `image` to see it upright. Phones store photos sideways.
    pub orientation: Orientation,
}

pub fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => "This file no longer exists.".to_owned(),
        std::io::ErrorKind::PermissionDenied => "Windows does not allow opening it.".to_owned(),
        _ => format!("Could not be opened: {error}."),
    })
}

fn decoder(bytes: &[u8]) -> Result<impl ImageDecoder + '_> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    reader.into_decoder().map_err(|_| BROKEN.to_owned())
}

/// Reads which way is up and what the colors mean, without decoding the picture.
pub fn details(bytes: &[u8], has_color: bool) -> Result<(Orientation, Option<Vec<u8>>)> {
    let mut decoder = decoder(bytes)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    // A profile for other channels, such as the CMYK of a print shop, does not fit.
    let space: &[u8] = if has_color { b"RGB " } else { b"GRAY" };
    let profile = decoder
        .icc_profile()
        .ok()
        .flatten()
        .filter(|p| p.get(16..20) == Some(space));
    Ok((orientation, profile))
}

/// Decodes a picture. The content decides about the format, not the name of the file.
pub fn decode(bytes: &[u8]) -> Result<Picture> {
    let image = DynamicImage::from_decoder(decoder(bytes)?).map_err(|_| BROKEN.to_owned())?;
    let color = image.color();
    let image = match (color.has_color(), color.has_alpha()) {
        (false, false) => DynamicImage::ImageLuma8(image.into_luma8()),
        (false, true) => DynamicImage::ImageLumaA8(image.into_luma_alpha8()),
        (true, false) => DynamicImage::ImageRgb8(image.into_rgb8()),
        (true, true) => DynamicImage::ImageRgba8(image.into_rgba8()),
    };
    let (orientation, profile) = details(bytes, color.has_color())?;
    Ok(Picture {
        image,
        profile,
        orientation,
    })
}

impl Picture {
    pub fn upright(mut self) -> Picture {
        self.image.apply_orientation(self.orientation);
        self.orientation = Orientation::NoTransforms;
        self
    }

    pub fn encode(&self, format: Format) -> Result<Vec<u8>> {
        let profile = self.profile.as_deref();
        match format {
            Format::Jpg => encode_jpg(&on_white(&self.image), GOOD_QUALITY, profile),
            Format::Png => encode_png(&self.image, profile),
        }
    }
}

/// Fills transparent parts with white, since JPG has no transparency.
fn on_white(image: &DynamicImage) -> DynamicImage {
    let blend = |value: u8, alpha: u8| {
        ((value as u32 * alpha as u32 + 255 * (255 - alpha as u32) + 127) / 255) as u8
    };
    match image {
        DynamicImage::ImageLumaA8(from) => {
            let mut to = image::GrayImage::new(from.width(), from.height());
            for (to, from) in to.pixels_mut().zip(from.pixels()) {
                to.0 = [blend(from.0[0], from.0[1])];
            }
            to.into()
        }
        DynamicImage::ImageRgba8(from) => {
            let mut to = image::RgbImage::new(from.width(), from.height());
            for (to, from) in to.pixels_mut().zip(from.pixels()) {
                let [r, g, b, a] = from.0;
                to.0 = [blend(r, a), blend(g, a), blend(b, a)];
            }
            to.into()
        }
        other => other.clone(),
    }
}

/// `image` must be gray or color without transparency.
pub fn encode_jpg(image: &DynamicImage, quality: u8, profile: Option<&[u8]>) -> Result<Vec<u8>> {
    let too_big = || "This image is too big for a JPG. Use PNG instead.".to_owned();
    let width = u16::try_from(image.width()).map_err(|_| too_big())?;
    let height = u16::try_from(image.height()).map_err(|_| too_big())?;
    let color = if image.color().has_color() {
        ColorType::Rgb
    } else {
        ColorType::Luma
    };
    let mut bytes = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut bytes, quality);
    // Sharing color between neighbors saves a lot, but blurs red text a little.
    encoder.set_sampling_factor(if quality >= 85 {
        SamplingFactor::R_4_4_4
    } else {
        SamplingFactor::R_4_2_0
    });
    encoder.set_optimized_huffman_tables(true);
    if let Some(profile) = profile {
        // Too long profiles are left out.
        let _ = encoder.add_icc_profile(profile);
    }
    encoder
        .encode(image.as_bytes(), width, height, color)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

pub fn encode_png(image: &DynamicImage, profile: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut encoder =
        PngEncoder::new_with_quality(&mut bytes, CompressionType::Default, FilterType::Adaptive);
    if let Some(profile) = profile {
        let _ = encoder.set_icc_profile(profile.to_vec());
    }
    let color: ExtendedColorType = image.color().into();
    encoder
        .write_image(image.as_bytes(), image.width(), image.height(), color)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

pub struct JpgInfo {
    pub width: u32,
    pub height: u32,
    /// 1 is gray, 3 is color, 4 is for printing.
    pub channels: u8,
}

/// Reads the size from the header of a JPG that every PDF reader can show.
pub fn jpg_info(bytes: &[u8]) -> Option<JpgInfo> {
    let mut rest = bytes.strip_prefix(&[0xFF, 0xD8])?;
    loop {
        let [0xFF, marker, ..] = *rest else {
            return None;
        };
        if marker == 0xFF {
            rest = &rest[1..];
            continue;
        }
        let length = u16::from_be_bytes([*rest.get(2)?, *rest.get(3)?]) as usize;
        let segment = rest.get(4..2 + length)?;
        match marker {
            // Baseline, extended and progressive.
            0xC0..=0xC2 => {
                let [8, h1, h2, w1, w2, channels, ..] = *segment else {
                    return None;
                };
                let height = u16::from_be_bytes([h1, h2]) as u32;
                let width = u16::from_be_bytes([w1, w2]) as u32;
                return (width > 0 && height > 0).then_some(JpgInfo {
                    width,
                    height,
                    channels,
                });
            }
            0xDA | 0xD9 => return None,
            _ => rest = &rest[2 + length..],
        }
    }
}
