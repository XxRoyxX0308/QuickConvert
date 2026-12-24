//! Makes small PDFs and pictures to test with.
#![allow(dead_code)]

use image::{DynamicImage, Rgb, RgbImage, Rgba, RgbaImage};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary, text_string};
use std::path::{Path, PathBuf};

pub const RED: [u8; 3] = [220, 40, 40];
pub const GREEN: [u8; 3] = [40, 180, 60];
pub const BLUE: [u8; 3] = [40, 60, 220];
pub const WHITE: [u8; 3] = [255, 255, 255];

/// An empty folder for one test. The place is always the same, so old files do not pile up.
pub fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("quickconvert-test")
        .join(env!("CARGO_CRATE_NAME"))
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Names of all files in a folder, sorted.
pub fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<String> = entries
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

pub fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(&a, b)| a.abs_diff(b) <= 12)
}

/// A PDF the way big programs write them: pages in groups that share settings, links that use
/// names, bookmarks, a form field on every page, and one list of pictures for all pages.
///
/// Every page is 300 x 400 points in its own color, with "Secret k of name" written on it, and a
/// square picture in the lower left corner.
pub fn report(path: &Path, name: &str, colors: &[[u8; 3]]) {
    let mut doc = Document::with_version("1.5");
    let tree = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let mut pictures = Dictionary::new();
    for i in 0..colors.len() {
        // The first pictures all have their own size, to be able to tell them apart.
        let side = 20 + i as i64 % 50;
        let picture = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => side, "Height" => side,
                "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8,
            },
            vec![0; (side * side) as usize],
        );
        pictures.set(format!("Im{i}"), doc.add_object(picture));
    }
    let resources = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font },
        "XObject" => pictures,
    });

    let pages: Vec<ObjectId> = colors.iter().map(|_| doc.new_object_id()).collect();
    let mut fields: Vec<Object> = Vec::new();
    for (i, (&page, color)) in pages.iter().zip(colors).enumerate() {
        let [r, g, b] = color.map(|c| c as f32 / 255.0);
        let content = format!(
            "{r} {g} {b} rg 0 0 300 400 re f 0 g BT /F1 12 Tf 60 370 Td (Secret {i} of {name}) Tj ET \
             q 40 0 0 40 10 10 cm /Im{i} Do Q"
        );
        let content = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        // A link to the last page, by name.
        let link = doc.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Link",
            "Rect" => vec![10.into(), 300.into(), 50.into(), 320.into()],
            "A" => dictionary! { "S" => "GoTo", "D" => Object::string_literal("the end") },
        });
        let field = doc.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx",
            "T" => Object::string_literal(format!("field{i}")),
            "V" => Object::string_literal(format!("Typed {i} in {name}")),
            "P" => page,
            "Rect" => vec![100.into(), 100.into(), 200.into(), 120.into()],
        });
        fields.push(field.into());
        doc.set_object(page, dictionary! {
            "Type" => "Page", "Contents" => content, "Annots" => vec![link.into(), field.into()],
        });
    }
    // Two groups of pages. The size comes from the top, the pictures from the groups.
    let (first, second) = pages.split_at(pages.len().div_ceil(2));
    let mut groups: Vec<Object> = Vec::new();
    for group in [first, second]
        .into_iter()
        .filter(|group| !group.is_empty())
    {
        let id = doc.new_object_id();
        for &page in group {
            doc.get_dictionary_mut(page).unwrap().set("Parent", id);
        }
        let kids: Vec<Object> = group.iter().map(|&page| page.into()).collect();
        doc.set_object(
            id,
            dictionary! {
                "Type" => "Pages", "Parent" => tree, "Count" => kids.len() as i64, "Kids" => kids,
                "Resources" => resources,
            },
        );
        groups.push(id.into());
    }
    doc.set_object(
        tree,
        dictionary! {
            "Type" => "Pages", "Kids" => groups, "Count" => pages.len() as i64,
            "MediaBox" => vec![0.into(), 0.into(), 300.into(), 400.into()],
        },
    );

    let (outlines, chapter, section) = (
        doc.new_object_id(),
        doc.new_object_id(),
        doc.new_object_id(),
    );
    let last = *pages.last().unwrap();
    doc.set_object(
        outlines,
        dictionary! { "First" => chapter, "Last" => chapter, "Count" => 1 },
    );
    doc.set_object(
        chapter,
        dictionary! {
            "Title" => text_string("\u{7b2c}\u{4e00}\u{7ae0}"), "Parent" => outlines,
            "Dest" => vec![pages[0].into(), "Fit".into()],
            "First" => section, "Last" => section, "Count" => -1,
        },
    );
    doc.set_object(
        section,
        dictionary! {
            "Title" => text_string("The end"), "Parent" => chapter,
            "Dest" => Object::string_literal("the end"),
        },
    );
    let info = doc.add_object(dictionary! { "Title" => text_string(name) });
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => tree, "Outlines" => outlines,
        "AcroForm" => dictionary! { "Fields" => fields, "DA" => Object::string_literal("/F1 0 Tf 0 g") },
        "Names" => dictionary! {
            "Dests" => dictionary! {
                "Names" => vec![
                    Object::string_literal("the end"),
                    dictionary! { "D" => vec![last.into(), "Fit".into()] }.into(),
                ],
            },
        },
    });
    doc.trailer.set("Root", catalog);
    doc.trailer.set("Info", info);
    doc.save(path).unwrap();
}

/// A picture that looks like a photo: smooth, with some fine detail.
pub fn photo(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
        let grain = ((x * 7919 + y * 104729) ^ (x * y)) % 23;
        let wave = ((u * 40.0).sin() * (v * 30.0).cos() * 30.0) as i32;
        let channel = |base: f32| (base as i32 + wave + grain as i32).clamp(0, 255) as u8;
        Rgb([
            channel(60.0 + u * 150.0),
            channel(90.0 + v * 110.0),
            channel(200.0 - u * 120.0),
        ])
    })
}

/// Left half red, upper right quarter green, lower right quarter blue.
pub fn three_colors(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        match (x < width / 2, y < height / 2) {
            (true, _) => Rgb(RED),
            (_, true) => Rgb(GREEN),
            _ => Rgb(BLUE),
        }
    })
}

/// A JPG that says how it has to be turned, like those of phones.
pub fn turned_jpg(path: &Path, image: &RgbImage, exif_orientation: u8) {
    let mut encoder = jpeg_encoder::Encoder::new_file(path, 95).unwrap();
    #[rustfmt::skip]
    let exif = [
        b'I', b'I', 42, 0, 8, 0, 0, 0, // header
        1, 0, 0x12, 1, 3, 0, 1, 0, 0, 0, exif_orientation, 0, 0, 0, // one entry
        0, 0, 0, 0,
    ];
    encoder.add_exif_metadata(&exif).unwrap();
    let (width, height) = (image.width() as u16, image.height() as u16);
    encoder
        .encode(image.as_raw(), width, height, jpeg_encoder::ColorType::Rgb)
        .unwrap();
}

/// Red on the left, see-through on the right.
pub fn half_clear(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, _| {
        if x < width / 2 {
            Rgba([RED[0], RED[1], RED[2], 255])
        } else {
            Rgba([0, 0, 0, 0])
        }
    })
}

/// A PDF with one A4 page that shows pictures, given as "content" and named streams.
pub fn page_with(path: &Path, content: &str, objects: Vec<(&str, Stream)>) {
    let mut doc = Document::with_version("1.5");
    let tree = doc.new_object_id();
    let mut pictures = Dictionary::new();
    for (name, mut stream) in objects {
        if let Ok(Object::Stream(mask)) = stream.dict.get(b"SMask").cloned() {
            let mask = doc.add_object(mask);
            stream.dict.set("SMask", mask);
        }
        pictures.set(name, doc.add_object(stream));
    }
    let content = doc.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => tree, "Contents" => content,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Resources" => dictionary! { "XObject" => pictures },
    });
    doc.set_object(
        tree,
        dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 },
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    doc.trailer.set("Root", catalog);
    doc.save(path).unwrap();
}

pub fn jpg_stream(image: &RgbImage) -> Stream {
    let bytes =
        quickconvert::images::encode_jpg(&DynamicImage::from(image.clone()), 95, None).unwrap();
    Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => image.width(),
            "Height" => image.height(), "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
        },
        bytes,
    )
}

/// The ways of locking that are found in real files, from old to new.
#[derive(Clone, Copy, Debug)]
pub enum Lock {
    Rc4,
    Aes128,
    Aes256,
}

/// Locks a PDF, so that it asks for a password. The owner can also use "owner".
pub fn lock(from: &Path, to: &Path, password: &str, kind: Lock) {
    use lopdf::encryption::crypt_filters::{Aes128CryptFilter, Aes256CryptFilter, CryptFilter};
    use lopdf::{EncryptionState, EncryptionVersion, Permissions};
    use std::{collections::BTreeMap, sync::Arc};
    let mut doc = Document::load(from).unwrap();
    let id = Object::string_literal("0123456789abcdef");
    doc.trailer.set("ID", vec![id.clone(), id]);
    let (owner_password, user_password) = ("owner", password);
    let permissions = Permissions::PRINTABLE;
    let filter = b"StdCF".to_vec();
    let filters = |f: Arc<dyn CryptFilter>| BTreeMap::from([(filter.clone(), f)]);
    let version = match kind {
        Lock::Rc4 => EncryptionVersion::V2 {
            document: &doc,
            owner_password,
            user_password,
            key_length: 128,
            permissions,
        },
        Lock::Aes128 => EncryptionVersion::V4 {
            document: &doc,
            encrypt_metadata: true,
            crypt_filters: filters(Arc::new(Aes128CryptFilter)),
            stream_filter: filter.clone(),
            string_filter: filter.clone(),
            owner_password,
            user_password,
            permissions,
        },
        Lock::Aes256 => EncryptionVersion::V5 {
            encrypt_metadata: true,
            crypt_filters: filters(Arc::new(Aes256CryptFilter)),
            file_encryption_key: b"0123456789abcdef0123456789abcdef",
            stream_filter: filter.clone(),
            string_filter: filter.clone(),
            owner_password,
            user_password,
            permissions,
        },
    };
    let state = EncryptionState::try_from(version).unwrap();
    doc.encrypt(&state).unwrap();
    doc.save(to).unwrap();
}
