//! Makes PDFs smaller. Most of the size of a big PDF is pictures with more pixels than anyone can
//! see, so those are scaled down and packed again. Text and drawings stay as sharp as they were.

use crate::job::Progress;
use crate::{Result, images, pdf};
use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, RgbImage};
use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// No picture is unpacked to more than this many bytes.
const MAX_UNPACKED: usize = 1 << 30;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Light,
    Balanced,
    Strong,
}

impl Level {
    /// Pixels per inch that are kept, and the JPG quality.
    fn settings(self) -> (f32, u8) {
        match self {
            Level::Light => (220.0, 85),
            Level::Balanced => (150.0, 75),
            Level::Strong => (96.0, 55),
        }
    }
}

pub fn compress(mut doc: Document, level: Level, progress: &Progress) -> Result<Vec<u8>> {
    let sizes = shown_sizes(&doc);
    let largest_page = largest_page(&doc);
    let mut masks = HashSet::new();
    let mut fixed = HashSet::new();
    for object in doc.objects.values() {
        let Object::Stream(stream) = object else {
            continue;
        };
        if let Ok(mask) = stream.dict.get(b"SMask").and_then(Object::as_reference) {
            masks.insert(mask);
            // The colors are mixed with the mask, so both need to keep their size.
            if doc
                .get_object(mask)
                .and_then(Object::as_stream)
                .is_ok_and(|m| m.dict.has(b"Matte"))
            {
                fixed.insert(mask);
            }
        }
    }
    let pictures: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|(id, object)| match object {
            Object::Stream(s) => {
                let mask = s.dict.get(b"SMask").and_then(Object::as_reference);
                s.dict
                    .get(b"Subtype")
                    .and_then(Object::as_name)
                    .is_ok_and(|t| t == b"Image")
                    && !fixed.contains(*id)
                    && !mask.is_ok_and(|mask| fixed.contains(&mask))
            }
            _ => false,
        })
        .map(|(&id, _)| id)
        .collect();

    progress.expect(pictures.len());
    let (dpi, quality) = level.settings();
    let smaller: Vec<(ObjectId, Stream)> = pictures
        .par_iter()
        .filter_map(|&id| {
            if progress.is_cancelled() {
                return None;
            }
            let stream = doc.get_object(id).ok()?.as_stream().ok()?;
            let (width, height) = sizes.get(&id).copied().unwrap_or(largest_page);
            let needed = (width / 72.0 * dpi, height / 72.0 * dpi);
            let quality = (!masks.contains(&id)).then_some(quality);
            let stream = shrink(&doc, stream, needed, quality);
            progress.step();
            Some((id, stream?))
        })
        .collect();
    progress.check()?;
    for (id, stream) in smaller {
        doc.objects.insert(id, stream.into());
    }

    // Private notes of drawing programs, and small previews that no reader uses any more.
    for object in doc.objects.values_mut() {
        let dict = match object {
            Object::Dictionary(dict) => dict,
            Object::Stream(stream) => &mut stream.dict,
            _ => continue,
        };
        dict.remove(b"PieceInfo");
        if dict.has_type(b"Page") {
            dict.remove(b"Thumb");
        }
    }
    doc.prune_objects();
    doc.compress();
    pdf::save(doc)
}

/// Packs one picture again. Returns `None` if that is not possible or does not help.
/// Without `quality`, nothing but the number of pixels changes.
fn shrink(
    doc: &Document,
    stream: &Stream,
    needed: (f32, f32),
    quality: Option<u8>,
) -> Option<Stream> {
    let dict = &stream.dict;
    let number = |key: &[u8]| dict.get_deref(key, doc).and_then(Object::as_i64).ok();
    let is_stencil = dict
        .get(b"ImageMask")
        .and_then(Object::as_bool)
        .unwrap_or(false);
    // A list of colors that are see-through does not survive any change of the colors.
    let has_color_key = dict
        .get_deref(b"Mask", doc)
        .is_ok_and(|mask| mask.as_array().is_ok());
    if is_stencil || has_color_key || !plain_decode(doc, dict) {
        return None;
    }

    let filters = if dict.has(b"Filter") {
        stream.filters().ok()?
    } else {
        vec![]
    };
    let was_jpg = filters == [b"DCTDecode"];
    let (image, space) = if was_jpg {
        let info = images::jpg_info(&stream.content)?;
        let space = Space::of(doc, dict.get(b"ColorSpace").ok()?)?;
        if space.palette.is_some() || space.channels != info.channels as usize {
            return None;
        }
        (images::decode(&stream.content).ok()?.image, space)
    } else {
        if number(b"BitsPerComponent")? != 8 {
            return None;
        }
        let known = |f: &&[u8]| {
            matches!(
                *f,
                b"FlateDecode" | b"LZWDecode" | b"ASCII85Decode" | b"ASCIIHexDecode"
            )
        };
        if !filters.iter().all(known) {
            return None;
        }
        let width = u32::try_from(number(b"Width")?).ok()?;
        let height = u32::try_from(number(b"Height")?).ok()?;
        let space = Space::of(doc, dict.get(b"ColorSpace").ok()?)?;
        let mut data = stream.get_plain_content_with_limit(MAX_UNPACKED).ok()?;
        let pixels = width as usize * height as usize;
        if let Some(palette) = &space.palette {
            let color = |&i: &u8| {
                palette
                    .get(i as usize)
                    .or(palette.last())
                    .cloned()
                    .unwrap_or_default()
            };
            data = data.get(..pixels)?.iter().flat_map(color).collect();
        }
        data.truncate(pixels * space.channels);
        let image = match space.channels {
            1 => DynamicImage::from(GrayImage::from_raw(width, height, data)?),
            _ => DynamicImage::from(RgbImage::from_raw(width, height, data)?),
        };
        (image, space)
    };

    let scale = (needed.0 / image.width() as f32).max(needed.1 / image.height() as f32);
    // Losing a few pixels only makes a picture blurry.
    let image = if scale < 0.9 {
        let side = |n: u32| ((n as f32 * scale).round() as u32).max(1);
        image.resize_exact(
            side(image.width()),
            side(image.height()),
            FilterType::Triangle,
        )
    } else {
        image
    };

    let jpg = quality.and_then(|quality| images::encode_jpg(&image, quality, None).ok());
    let exact = if was_jpg {
        None
    } else {
        pdf::lossless(&image).ok()
    };
    // Screenshots and drawings look better without JPG, and are often small enough.
    let mut packed = match (jpg, exact) {
        (Some(jpg), Some(exact)) if jpg.len() * 5 > exact.content.len() * 3 => exact,
        (Some(jpg), _) => {
            let mut stream = Stream::new(Dictionary::new(), jpg);
            stream.dict.set("Filter", "DCTDecode");
            stream
        }
        (None, exact) => exact?,
    };
    if packed.content.len() * 10 > stream.content.len() * 9 {
        return None;
    }
    let mut new = dict.clone();
    for key in [&b"Filter"[..], b"DecodeParms", b"Decode", b"Length"] {
        new.remove(key);
    }
    new.extend(&packed.dict);
    new.set("Width", image.width());
    new.set("Height", image.height());
    new.set("BitsPerComponent", 8);
    new.set("ColorSpace", space.name);
    packed.dict = new;
    Some(packed)
}

/// Whether the values mean what they say. Some files turn black and white around.
fn plain_decode(doc: &Document, dict: &Dictionary) -> bool {
    let Ok(ranges) = dict.get_deref(b"Decode", doc).and_then(Object::as_array) else {
        return true;
    };
    let ranges: Vec<f32> = ranges.iter().filter_map(|v| v.as_float().ok()).collect();
    ranges
        .chunks(2)
        .all(|range| range == [0.0, 1.0] || range == [0.0, 255.0])
}

/// What the numbers of a picture mean.
struct Space {
    channels: usize,
    /// How to call this in the new file.
    name: Object,
    /// For pictures that store a number for each of a few colors.
    palette: Option<Vec<Vec<u8>>>,
}

impl Space {
    /// `None` for the colors of print shops and other rare ones. Those pictures stay as they are.
    fn of(doc: &Document, object: &Object) -> Option<Space> {
        let plain = |channels| {
            Some(Space {
                channels,
                name: object.clone(),
                palette: None,
            })
        };
        let (_, value) = doc.dereference(object).ok()?;
        if let Ok(name) = value.as_name() {
            return match name {
                b"DeviceGray" | b"CalGray" => plain(1),
                b"DeviceRGB" | b"CalRGB" => plain(3),
                _ => None,
            };
        }
        let parts = value.as_array().ok()?;
        match parts.first()?.as_name().ok()? {
            b"DeviceGray" | b"CalGray" => plain(1),
            b"DeviceRGB" | b"CalRGB" => plain(3),
            b"ICCBased" => {
                let profile = doc.dereference(parts.get(1)?).ok()?.1.as_stream().ok()?;
                match profile.dict.get_deref(b"N", doc).ok()?.as_i64().ok()? {
                    1 => plain(1),
                    3 => plain(3),
                    _ => None,
                }
            }
            b"Indexed" => {
                let base = parts.get(1)?;
                // A list of colors cannot be made of another one. Broken files even use themselves.
                if let Ok([Object::Name(name), ..]) =
                    doc.dereference(base).ok()?.1.as_array().map(Vec::as_slice)
                    && name == b"Indexed"
                {
                    return None;
                }
                let base = Space::of(doc, base)?;
                let colors = match doc.dereference(parts.get(3)?).ok()?.1 {
                    Object::String(bytes, _) => bytes.clone(),
                    Object::Stream(stream) => stream.get_plain_content_with_limit(1 << 16).ok()?,
                    _ => return None,
                };
                let palette = colors
                    .chunks_exact(base.channels)
                    .map(<[u8]>::to_vec)
                    .collect();
                Some(Space {
                    palette: Some(palette),
                    ..base
                })
            }
            _ => None,
        }
    }
}

fn largest_page(doc: &Document) -> (f32, f32) {
    let mut largest = (1.0_f32, 1.0_f32);
    for page in doc.page_iter() {
        let sides = pdf::inherited(doc, page, b"MediaBox").and_then(|media| {
            let sides = doc.dereference(&media).ok()?.1.as_array().ok()?;
            let sides: Vec<f32> = sides
                .iter()
                .filter_map(|s| doc.dereference(s).ok()?.1.as_float().ok())
                .collect();
            <[f32; 4]>::try_from(sides).ok()
        });
        let [x1, y1, x2, y2] = sides.unwrap_or([0.0, 0.0, 612.0, 792.0]);
        // Whichever way the picture is turned, it cannot be shown any bigger.
        let side = (x2 - x1).abs().max((y2 - y1).abs());
        largest = (largest.0.max(side), largest.1.max(side));
    }
    largest
}

/// How big every picture is shown, in points. If it is there more than once, the biggest counts.
fn shown_sizes(doc: &Document) -> HashMap<ObjectId, (f32, f32)> {
    let mut finder = Finder {
        doc,
        sizes: HashMap::new(),
        drawings: 0,
    };
    for page in doc.page_iter() {
        let Ok(content) = doc.get_page_content_with_limit(page, MAX_UNPACKED) else {
            continue;
        };
        let Some(resources) = pdf::inherited(doc, page, b"Resources") else {
            continue;
        };
        if let Ok((_, Object::Dictionary(resources))) = doc.dereference(&resources) {
            finder.walk(&content, resources, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 0);
        }
    }
    finder.sizes
}

type Matrix = [f32; 6];

fn multiply(m: Matrix, n: Matrix) -> Matrix {
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

fn matrix(doc: &Document, numbers: &[Object]) -> Option<Matrix> {
    let numbers: Vec<f32> = numbers
        .iter()
        .filter_map(|n| doc.dereference(n).ok()?.1.as_float().ok())
        .collect();
    numbers.try_into().ok()
}

struct Finder<'a> {
    doc: &'a Document,
    sizes: HashMap<ObjectId, (f32, f32)>,
    /// Drawings inside drawings can add up to millions, so there is a limit.
    drawings: usize,
}

impl Finder<'_> {
    fn walk(&mut self, content: &[u8], resources: &Dictionary, start: Matrix, depth: usize) {
        let doc = self.doc;
        let Ok(content) = Content::decode(content) else {
            return;
        };
        let objects = resources
            .get_deref(b"XObject", doc)
            .and_then(Object::as_dict);
        let Ok(objects) = objects else { return };
        let mut current = start;
        let mut saved = Vec::new();
        for operation in &content.operations {
            match operation.operator.as_str() {
                "q" => saved.push(current),
                "Q" => current = saved.pop().unwrap_or(start),
                "cm" => {
                    if let Some(change) = matrix(doc, &operation.operands) {
                        current = multiply(change, current);
                    }
                }
                "Do" => {
                    let name = operation
                        .operands
                        .first()
                        .and_then(|name| name.as_name().ok());
                    let object = name.and_then(|name| objects.get(name).ok());
                    let Some(Ok((Some(id), Object::Stream(stream)))) =
                        object.map(|object| doc.dereference(object))
                    else {
                        continue;
                    };
                    match stream.dict.get(b"Subtype").and_then(Object::as_name) {
                        Ok(b"Image") => {
                            let [a, b, c, d, ..] = current;
                            let mask = stream.dict.get(b"SMask").and_then(Object::as_reference);
                            for id in [Some(id), mask.ok()].into_iter().flatten() {
                                let size = self.sizes.entry(id).or_default();
                                size.0 = size.0.max(a.hypot(b));
                                size.1 = size.1.max(c.hypot(d));
                            }
                        }
                        Ok(b"Form") if depth < 12 && self.drawings < 20_000 => {
                            self.drawings += 1;
                            let own = stream
                                .dict
                                .get_deref(b"Resources", doc)
                                .and_then(Object::as_dict);
                            let place = stream
                                .dict
                                .get_deref(b"Matrix", doc)
                                .and_then(Object::as_array);
                            let place = place.ok().and_then(|numbers| matrix(doc, numbers));
                            let inner = place.map_or(current, |place| multiply(place, current));
                            if let Ok(content) = stream.get_plain_content_with_limit(MAX_UNPACKED) {
                                self.walk(&content, own.unwrap_or(resources), inner, depth + 1);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}
