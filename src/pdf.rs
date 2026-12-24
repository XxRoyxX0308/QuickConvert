//! Taking pages out of PDFs and putting them into a new one.
//!
//! A new PDF is always built from nothing, and only what its pages use is copied. So a page that
//! was left out cannot stay hidden inside the file.

use crate::letters::Letters;
use crate::marks::{self, Area, Mark, Needs, Photo};
use crate::{Result, images, render};
use image::metadata::Orientation;
use image::{DynamicImage, GrayImage, RgbImage};
use lopdf::content::Content;
use lopdf::{
    Dictionary, Document, LoadOptions, Object, ObjectId, Stream, decode_text_string, dictionary,
    text_string,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

/// Deeper than any real bookmark list or form. Broken files can contain circles.
const MAX_DEPTH: usize = 40;

/// Opens a PDF. The password is empty for files that have none.
pub fn open(path: &Path, password: &str) -> Result<Document> {
    read(&images::read(path)?, password)
}

/// The same for a PDF that is in memory already.
pub fn read(bytes: &[u8], password: &str) -> Result<Document> {
    let options = LoadOptions::with_password(password);
    let doc = Document::load_mem_with_options(bytes, options).map_err(|error| match error {
        lopdf::Error::InvalidPassword => render::LOCKED,
        lopdf::Error::Decryption(_) => render::UNKNOWN_LOCK,
        _ => render::DAMAGED,
    })?;
    if doc.trailer.has(b"Encrypt") {
        return Err(render::LOCKED.to_owned());
    }
    if doc.page_iter().next().is_none() {
        return Err(render::DAMAGED.to_owned());
    }
    Ok(doc)
}

/// The same PDF without its password. `None` if it was not protected at all.
pub fn unlock(mut doc: Document) -> Result<Option<Vec<u8>>> {
    if !doc.was_encrypted() {
        return Ok(None);
    }
    // The description of the protection is still there, but nothing uses it any more.
    doc.prune_objects();
    save(doc).map(Some)
}

pub fn save(mut doc: Document) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    doc.save_modern(&mut bytes)
        .map_err(|error| format!("The PDF could not be written: {error}"))?;
    Ok(bytes)
}

/// How many bytes a PDF would have.
pub fn saved_size(doc: &mut Document) -> u64 {
    struct Counter(u64);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len() as u64;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    let _ = doc.save_modern(&mut counter);
    counter.0
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Paper {
    /// A page with the shape of the picture.
    Picture,
    A4,
    Letter,
    /// The short and the long side in points.
    Sides(f64, f64),
}

impl Paper {
    /// Paper like the first page of a PDF, which has this width and height.
    pub fn like((width, height): (f64, f64)) -> Paper {
        if width.min(height) >= 72.0 {
            Paper::Sides(width.min(height), width.max(height))
        } else {
            Paper::A4
        }
    }
}

/// Left, bottom, right and top of a rectangle. Files can have its corners in any order.
fn edges(doc: &Document, corners: &Object) -> Option<[f64; 4]> {
    let corners = doc.dereference(corners).ok()?.1.as_array().ok()?;
    let corners: Vec<f64> = corners
        .iter()
        .filter_map(|c| doc.dereference(c).ok()?.1.as_float_f64().ok())
        .collect();
    let [x1, y1, x2, y2] = corners.try_into().ok()?;
    Some([x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)])
}

/// The visible part of a page.
pub fn area(doc: &Document, page: ObjectId) -> Area {
    let edges = |key: &[u8]| edges(doc, &inherited(doc, page, key)?);
    let [x1, y1, x2, y2] = edges(b"MediaBox").unwrap_or(LETTER);
    let inner = edges(b"CropBox").unwrap_or([x1, y1, x2, y2]);
    let turn = inherited(doc, page, b"Rotate")
        .and_then(|turn| doc.dereference(&turn).ok()?.1.as_float().ok());
    Area {
        edges: [
            x1.max(inner[0]),
            y1.max(inner[1]),
            x2.min(inner[2]),
            y2.min(inner[3]),
        ],
        turn: (turn.unwrap_or(0.0) as i64).rem_euclid(360),
    }
}

/// The size of pages that do not say how big they are.
const LETTER: [f64; 4] = [0.0, 0.0, 612.0, 792.0];

/// A page for the new PDF.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct PageEdit {
    /// The file it comes from, counted from 0.
    pub file: usize,
    /// Its number in that file, counted from 0.
    pub page: usize,
    /// How far to turn it clockwise: 0, 90, 180 or 270 degrees.
    pub turn: u16,
    /// What was put on the page, from bottom to top.
    pub marks: Vec<Arc<Mark>>,
}

/// A picture that is packed for a PDF.
#[derive(Clone)]
pub struct Picture {
    colors: Stream,
    /// 1 for gray, 3 for color.
    channels: i64,
    profile: Option<Vec<u8>>,
    /// How see-through every pixel is, if any is.
    mask: Option<Stream>,
    width: u32,
    height: u32,
    orientation: Orientation,
}

impl Picture {
    pub fn pack(bytes: &[u8]) -> Result<Picture> {
        // A JPG goes in as it is, without losing quality.
        if let Some(info) = images::jpg_info(bytes)
            && matches!(info.channels, 1 | 3)
        {
            let (orientation, profile) = images::details(bytes, info.channels == 3)?;
            let (width, height) = (info.width, info.height);
            let colors = Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => width,
                    "Height" => height,
                    "BitsPerComponent" => 8,
                    "Filter" => "DCTDecode",
                },
                bytes.to_vec(),
            );
            let channels = info.channels as i64;
            return Ok(Picture {
                colors,
                channels,
                profile,
                mask: None,
                width,
                height,
                orientation,
            });
        }

        let images::Picture {
            image,
            profile,
            orientation,
        } = images::decode(bytes)?;
        let (width, height) = (image.width(), image.height());
        let (colors, alpha) = split_alpha(image);
        let channels = if colors.color().has_color() { 3 } else { 1 };
        let mask = match alpha {
            Some(alpha) => {
                let mut mask = lossless(&alpha.into())?;
                mask.dict.set("ColorSpace", "DeviceGray");
                Some(mask)
            }
            None => None,
        };
        let colors = lossless(&colors)?;
        Ok(Picture {
            colors,
            channels,
            profile,
            mask,
            width,
            height,
            orientation,
        })
    }

    /// Width and height in pixels, when it stands upright.
    pub fn upright_size(&self) -> (u32, u32) {
        let sideways = matches!(
            self.orientation,
            Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH
        );
        if sideways {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    /// The numbers that make it stand upright, for the command `cm`.
    pub fn upright(&self) -> String {
        turn(self.orientation).map(|n| n.to_string()).join(" ")
    }
}

/// Makes a PDF out of a picture, so that it can be edited like any other.
pub fn from_picture(bytes: &[u8], paper: Paper) -> Result<Vec<u8>> {
    let mut builder = Builder::new();
    builder.add_picture(Picture::pack(bytes)?, paper, false);
    builder.finish()
}

/// Builds a new PDF, page by page.
pub struct Builder {
    doc: Document,
    page_tree: ObjectId,
    pages: Vec<Object>,
    bookmarks: Vec<ObjectId>,
    form: Dictionary,
    fields: Vec<Object>,
    field_names: HashSet<String>,
    layers: Option<Dictionary>,
    letters: Letters,
    /// Pictures that were put on pages. Many pages can have the same one.
    photos: Vec<(Arc<Photo>, ObjectId)>,
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    pub fn new() -> Builder {
        let mut doc = Document::with_version("1.7");
        let page_tree = doc.new_object_id();
        Builder {
            doc,
            page_tree,
            pages: Vec::new(),
            bookmarks: Vec::new(),
            form: Dictionary::new(),
            fields: Vec::new(),
            field_names: HashSet::new(),
            layers: None,
            letters: Letters::default(),
            photos: Vec::new(),
        }
    }

    /// Adds a whole PDF, with a bookmark called `title` that holds the bookmarks of the file.
    pub fn add_file(&mut self, source: &Document, title: &str) {
        let pages: Vec<(ObjectId, u16)> = source.page_iter().map(|page| (page, 0)).collect();
        let start = self.pages.len();
        let mut copier = Copier::new(source, &mut self.doc, &pages);
        copy_pages(&mut copier, &pages, self.page_tree, &mut self.pages);
        let children = copier.all_bookmarks();
        copy_extras(
            copier,
            &pages,
            &mut self.form,
            &mut self.fields,
            &mut self.field_names,
            &mut self.layers,
        );
        self.add_bookmark(title, start, &children);
    }

    /// Adds pages of several PDFs, in the given order. Every PDF comes with its title, which
    /// becomes a bookmark if there is more than one.
    pub fn add_pages(&mut self, sources: &[(Document, String)], chosen: &[PageEdit]) -> Result<()> {
        let start = self.pages.len();
        let mut files: Vec<usize> = Vec::new();
        for edit in chosen {
            if !files.contains(&edit.file) {
                files.push(edit.file);
            }
        }
        // One file after the other, since pages of the same file share a lot.
        let mut places = Vec::new();
        for &file in &files {
            let (source, title) = sources.get(file).ok_or("A file is missing.")?;
            let own = || {
                chosen
                    .iter()
                    .enumerate()
                    .filter(|(_, edit)| edit.file == file)
            };
            let edits: Vec<&PageEdit> = own().map(|(_, edit)| edit).collect();
            let first = self.pages.len();
            let bookmarks = self.add_from(source, &edits)?;
            // The new PDF keeps its title and author, unless there are several.
            if files.len() > 1 {
                self.doc.trailer.remove(b"Info");
            }
            places.extend(own().map(|(place, _)| place));
            if files.len() > 1 {
                self.add_bookmark(title, first, &bookmarks);
            } else if edits.len() > 1 {
                // A single page does not need any.
                self.bookmarks.extend(bookmarks);
            }
        }
        let mut added: Vec<(usize, Object)> = places
            .into_iter()
            .zip(self.pages.split_off(start))
            .collect();
        added.sort_by_key(|(place, _)| *place);
        self.pages.extend(added.into_iter().map(|(_, page)| page));
        Ok(())
    }

    /// Adds some pages of one PDF. Returns its bookmarks, as far as they still lead somewhere.
    fn add_from(&mut self, source: &Document, edits: &[&PageEdit]) -> Result<Vec<ObjectId>> {
        let all: Vec<ObjectId> = source.page_iter().collect();
        let mut pages: Vec<(ObjectId, u16)> = Vec::new();
        for edit in edits {
            let page = all
                .get(edit.page)
                .ok_or_else(|| format!("Page {} cannot be read.", edit.page + 1))?;
            pages.push((*page, edit.turn));
        }
        let first = self.pages.len();
        let mut copier = Copier::new(source, &mut self.doc, &pages);
        // Links, forms and notes can lead to other pages. Those must not come along.
        let shown = shown_on(source, &pages);
        for &page in all.iter().filter(|page| !copier.ids.contains_key(page)) {
            copier.gone.insert(page);
            let hidden = annotations(source, page)
                .into_iter()
                .filter(|id| !shown.contains(id));
            copier.gone.extend(hidden);
        }
        copy_pages(&mut copier, &pages, self.page_tree, &mut self.pages);
        let bookmarks = copier.all_bookmarks();
        if let Ok(info) = source.trailer.get(b"Info").and_then(Object::as_reference) {
            let info = copier.reference(info);
            copier.target.trailer.set("Info", info);
        }
        copy_extras(
            copier,
            &pages,
            &mut self.form,
            &mut self.fields,
            &mut self.field_names,
            &mut self.layers,
        );
        for (i, (edit, (page, _))) in edits.iter().zip(&pages).enumerate() {
            if !edit.marks.is_empty()
                && let Some(&Object::Reference(copy)) = self.pages.get(first + i)
            {
                self.put_marks(copy, area(source, *page), &edit.marks)?;
            }
        }
        Ok(bookmarks)
    }

    /// Draws marks on top of a page.
    fn put_marks(&mut self, page: ObjectId, area: Area, marks: &[Arc<Mark>]) -> Result<()> {
        let mut needs = Needs {
            doc: &mut self.doc,
            letters: &mut self.letters,
            fonts: Dictionary::new(),
            photos: Vec::new(),
            has_marker: false,
        };
        let (below_all, others): (Vec<_>, Vec<_>) = marks.iter().partition(|mark| mark.is_marker());
        let commands: String = below_all
            .into_iter()
            .chain(others)
            .map(|mark| marks::commands(mark, &mut needs))
            .collect();
        let Needs {
            fonts,
            photos,
            has_marker,
            ..
        } = needs;
        let mut resources = dictionary! { "Font" => fonts };
        if has_marker {
            let through = dictionary! { "Type" => "ExtGState", "BM" => "Multiply" };
            resources.set("ExtGState", dictionary! { "M" => through });
        }
        let mut pictures = Dictionary::new();
        for (i, photo) in photos.into_iter().enumerate() {
            pictures.set(format!("P{i}"), self.photo(photo));
        }
        resources.set("XObject", pictures);
        // The marks are a drawing of their own. So they cannot mix with what the page uses.
        let (width, height) = area.size();
        let drawing = self.doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), width.into(), height.into()],
                "Matrix" => area.matrix().map(Object::from).to_vec(),
                "Resources" => resources,
            },
            commands.into_bytes(),
        ));

        let doc = &mut self.doc;
        // Form fields are drawn after the page, and would hide the marks. So the ones in the same
        // place become a part of the page.
        let fields = below(doc, page, &area, marks);
        for field in &fields {
            if let Ok(look) = doc
                .get_object_mut(field.look)
                .and_then(Object::as_stream_mut)
            {
                look.dict.set("Type", "XObject");
                look.dict.set("Subtype", "Form");
            }
        }
        let is_kept = |note: &Object| fields.iter().all(|field| field.note != *note);
        self.fields.retain(is_kept);
        let content = doc
            .get_page_content_with_limit(page, lopdf::DEFAULT_MAX_DECOMPRESSED_SIZE)
            .unwrap_or_default();
        let (before, after) = unsaved(&content);
        let page_dict = doc.get_dictionary(page).map_err(|e| e.to_string())?;
        let own = |dict: &Dictionary, key: &[u8]| {
            let found = dict.get_deref(key, doc).and_then(Object::as_dict);
            found.cloned().unwrap_or_default()
        };
        let mut resources = own(page_dict, b"Resources");
        let mut objects = own(&resources, b"XObject");
        let mut free = (1..).map(|n| format!("Marks{n}"));
        let mut add = |object: ObjectId| {
            let name = free.find(|name| !objects.has(name.as_bytes()));
            let name = name.unwrap_or_default();
            objects.set(name.as_str(), object);
            name
        };
        let mut end = " Q".repeat(after);
        for field in &fields {
            let [w, h, x, y] = field.place;
            end += &format!(" q {w} 0 0 {h} {x} {y} cm /{} Do Q", add(field.look));
        }
        end += &format!(" /{} Do", add(drawing));
        resources.set("XObject", objects);
        let notes = page_dict.get_deref(b"Annots", doc);
        let notes = notes.and_then(Object::as_array).cloned();
        let mut commands = |text: String| {
            let stream = Stream::new(Dictionary::new(), text.into_bytes());
            doc.add_object(stream)
        };
        let start = commands("q ".repeat(before));
        let end = commands(end);
        let old = doc.get_page_contents(page);
        let contents = [vec![start], old, vec![end]].concat();
        let contents: Vec<Object> = contents.into_iter().map(Object::from).collect();
        let page_dict = doc.get_dictionary_mut(page).map_err(|e| e.to_string())?;
        page_dict.set("Contents", contents);
        page_dict.set("Resources", resources);
        if let Ok(mut notes) = notes {
            notes.retain(is_kept);
            page_dict.set("Annots", notes);
        }
        Ok(())
    }

    /// Adds a picture for marks, or finds it if another page has it already.
    fn photo(&mut self, photo: Arc<Photo>) -> ObjectId {
        if let Some((_, id)) = self.photos.iter().find(|(old, _)| Arc::ptr_eq(old, &photo)) {
            return *id;
        }
        let id = self.picture_object(photo.packed.clone());
        self.photos.push((photo, id));
        id
    }

    /// Adds a bookmark for the page at `index`, with others below it.
    fn add_bookmark(&mut self, title: &str, index: usize, children: &[ObjectId]) {
        let Some(page) = self.pages.get(index).cloned() else {
            return;
        };
        let place = vec![page, "XYZ".into(), Object::Null, Object::Null, Object::Null];
        let bookmark = self.doc.add_object(dictionary! {
            "Title" => text_string(title),
            "Dest" => place,
        });
        link_bookmarks(&mut self.doc, bookmark, children);
        self.bookmarks.push(bookmark);
    }

    /// Adds a page with one picture on it, and a bookmark called `title`.
    pub fn add_picture_file(&mut self, picture: Picture, paper: Paper, title: &str) {
        self.add_picture(picture, paper, false);
        self.add_bookmark(title, self.pages.len() - 1, &[]);
    }

    /// Adds a page with one picture on it.
    pub fn add_picture(&mut self, picture: Picture, paper: Paper, border: bool) {
        let (w, h) = picture.upright_size();
        let (w, h) = (w as f64, h as f64);
        let border = if border { 28.0 } else { 0.0 };
        let turned = |short: f64, long: f64| if w > h { (long, short) } else { (short, long) };
        let paper = match paper {
            Paper::Picture => None,
            Paper::A4 => Some(turned(595.0, 842.0)),
            Paper::Letter => Some(turned(612.0, 792.0)),
            Paper::Sides(short, long) => Some(turned(short, long)),
        };
        let (room_w, room_h) = paper.map_or((842.0, 842.0), |(w, h)| {
            (w - 2.0 * border, h - 2.0 * border)
        });
        // Tiny pictures are not blown up: a point holds at least one pixel.
        let scale = (room_w / w).min(room_h / h).min(1.0);
        let (w, h) = ((w * scale).max(1.0), (h * scale).max(1.0));
        let (page_w, page_h) = paper.unwrap_or((w + 2.0 * border, h + 2.0 * border));
        let (x, y) = ((page_w - w) / 2.0, (page_h - h) / 2.0);

        let content = format!("q {w} 0 0 {h} {x} {y} cm {} cm /Im Do Q", picture.upright());
        let picture = self.picture_object(picture);
        let content = self
            .doc
            .add_object(Stream::new(Dictionary::new(), content.into_bytes()));
        let page = self.doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => self.page_tree,
            "MediaBox" => vec![0.into(), 0.into(), page_w.into(), page_h.into()],
            "Contents" => content,
            "Resources" => dictionary! { "XObject" => dictionary! { "Im" => picture } },
        });
        self.pages.push(page.into());
    }

    fn picture_object(&mut self, picture: Picture) -> ObjectId {
        let mut colors = picture.colors;
        let space = self.color_space(picture.channels, picture.profile);
        colors.dict.set("ColorSpace", space);
        if let Some(mask) = picture.mask {
            let mask = self.doc.add_object(mask);
            colors.dict.set("SMask", mask);
        }
        self.doc.add_object(colors)
    }

    fn color_space(&mut self, channels: i64, profile: Option<Vec<u8>>) -> Object {
        let plain = if channels == 3 {
            "DeviceRGB"
        } else {
            "DeviceGray"
        };
        let Some(profile) = profile else {
            return plain.into();
        };
        let profile = Stream::new(
            dictionary! { "N" => channels, "Alternate" => plain },
            profile,
        );
        let profile = self.doc.add_object(profile);
        vec!["ICCBased".into(), profile.into()].into()
    }

    pub fn finish(self) -> Result<Vec<u8>> {
        save(self.build()?)
    }

    pub fn build(mut self) -> Result<Document> {
        self.letters.finish(&mut self.doc)?;
        let mut catalog = dictionary! { "Type" => "Catalog", "Pages" => self.page_tree };
        if !self.fields.is_empty() {
            self.form.set("Fields", self.fields);
            catalog.set("AcroForm", self.form);
        }
        if let Some(layers) = self.layers {
            catalog.set("OCProperties", layers);
        }
        if !self.bookmarks.is_empty() {
            let outlines = self.doc.add_object(dictionary! { "Type" => "Outlines" });
            link_bookmarks(&mut self.doc, outlines, &self.bookmarks);
            if let Ok(outlines) = self.doc.get_dictionary_mut(outlines) {
                outlines.set("Count", self.bookmarks.len() as i64);
            }
            catalog.set("Outlines", outlines);
        }
        let count = self.pages.len() as i64;
        let tree = dictionary! { "Type" => "Pages", "Kids" => self.pages, "Count" => count };
        self.doc.set_object(self.page_tree, tree);
        let catalog = self.doc.add_object(catalog);
        self.doc.trailer.set("Root", catalog);
        self.doc.compress();
        Ok(self.doc)
    }
}

/// A form field, or a note that some program put on a page.
struct Field {
    /// How the page mentions it.
    note: Object,
    /// The drawing of it.
    look: ObjectId,
    /// Width, height, x and y that put the drawing into its place.
    place: [f64; 4],
}

/// Form fields and notes that are in the same place as one of the marks.
fn below(doc: &Document, page: ObjectId, area: &Area, marks: &[Arc<Mark>]) -> Vec<Field> {
    let notes = doc
        .get_dictionary(page)
        .and_then(|page| page.get_deref(b"Annots", doc))
        .and_then(Object::as_array);
    let marks: Vec<[f64; 4]> = marks
        .iter()
        .map(|mark| {
            let frame = mark.frame();
            area.on_paper(frame.at(0.0, 0.0), frame.at(1.0, 1.0))
        })
        .collect();
    let field = |note: &Object| -> Option<Field> {
        let dict = doc.dereference(note).ok()?.1.as_dict().ok()?;
        const HIDDEN: i64 = 2 | 32;
        let flags = dict.get_deref(b"F", doc).and_then(Object::as_i64);
        if flags.unwrap_or(0) & HIDDEN != 0 {
            return None;
        }
        let [x1, y1, x2, y2] = edges(doc, dict.get(b"Rect").ok()?)?;
        let meets = |m: &[f64; 4]| m[0] < x2 && m[2] > x1 && m[1] < y2 && m[3] > y1;
        if !marks.iter().any(meets) {
            return None;
        }
        let looks = dict.get_deref(b"AP", doc).ok()?.as_dict().ok()?;
        let mut look = doc.dereference(looks.get(b"N").ok()?).ok()?;
        // Check boxes have a drawing for each state.
        if let Object::Dictionary(states) = look.1 {
            let state = dict.get(b"AS").and_then(Object::as_name).ok()?;
            look = doc.dereference(states.get(state).ok()?).ok()?;
        }
        let drawing = look.1.as_stream().ok()?;
        let [left, bottom, right, top] = edges(doc, drawing.dict.get(b"BBox").ok()?)?;
        let matrix: Option<Vec<f64>> = drawing
            .dict
            .get_deref(b"Matrix", doc)
            .and_then(Object::as_array)
            .ok()
            .map(|m| m.iter().filter_map(|n| n.as_float_f64().ok()).collect());
        let m: [f64; 6] = matrix
            .and_then(|m| m.try_into().ok())
            .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        // The box around the drawing, after its own turning, is stretched to fill the place.
        let corners = [(left, bottom), (right, bottom), (left, top), (right, top)];
        let xs = corners.map(|(x, y)| m[0] * x + m[2] * y + m[4]);
        let ys = corners.map(|(x, y)| m[1] * x + m[3] * y + m[5]);
        let range = |n: [f64; 4]| {
            (
                n.into_iter().fold(f64::MAX, f64::min),
                n.into_iter().fold(f64::MIN, f64::max),
            )
        };
        let ((left, right), (bottom, top)) = (range(xs), range(ys));
        let stretch = |to: f64, from: f64| if from > 0.0 { to / from } else { 1.0 };
        let (w, h) = (
            stretch(x2 - x1, right - left),
            stretch(y2 - y1, top - bottom),
        );
        Some(Field {
            note: note.clone(),
            look: look.0?,
            place: [w, h, x1 - w * left, y1 - h * bottom],
        })
    };
    notes.map_or(Vec::new(), |notes| notes.iter().filter_map(field).collect())
}

/// Pages can change where and how things are drawn, and leave it like that. This finds out how
/// often to save the state before the page, and how often to go back afterwards.
fn unsaved(content: &[u8]) -> (usize, usize) {
    let (mut depth, mut lowest) = (0i64, 0i64);
    if let Ok(content) = Content::decode(content) {
        for operation in &content.operations {
            match operation.operator.as_str() {
                "q" => depth += 1,
                "Q" => depth -= 1,
                _ => {}
            }
            lowest = lowest.min(depth);
        }
    }
    let before = 1 - lowest;
    (before as usize, (before + depth) as usize)
}

/// Copies objects from one PDF to another.
struct Copier<'a> {
    source: &'a Document,
    target: &'a mut Document,
    /// Old number -> new number.
    ids: HashMap<ObjectId, ObjectId>,
    /// Pages that are left out, and everything that sits on them.
    gone: HashSet<ObjectId>,
    /// Places in the document that links call by name.
    places: HashMap<Vec<u8>, Object>,
    queue: Vec<ObjectId>,
}

impl<'a> Copier<'a> {
    /// Starts with the pages, so that everything that leads to them finds their new number.
    fn new(
        source: &'a Document,
        target: &'a mut Document,
        pages: &[(ObjectId, u16)],
    ) -> Copier<'a> {
        let mut ids = HashMap::new();
        for &(page, _) in pages {
            ids.entry(page).or_insert_with(|| target.new_object_id());
        }
        Copier {
            source,
            target,
            ids,
            gone: HashSet::new(),
            places: named_places(source),
            queue: Vec::new(),
        }
    }

    fn reference(&mut self, id: ObjectId) -> Object {
        if self.gone.contains(&id) || !self.source.has_object(id) {
            return Object::Null;
        }
        if let Some(&new) = self.ids.get(&id) {
            return new.into();
        }
        let new = self.target.new_object_id();
        self.ids.insert(id, new);
        self.queue.push(id);
        new.into()
    }

    fn copy(&mut self, object: &Object) -> Object {
        match object {
            Object::Reference(id) => self.reference(*id),
            Object::Array(items) => {
                // The page of a link stays as an empty place, everything else can just go.
                let is_place = matches!(
                    items.as_slice(),
                    [Object::Reference(_), Object::Name(_), ..]
                );
                let kept = |item: &&Object| match item {
                    Object::Reference(id) => is_place || !self.gone.contains(id),
                    _ => true,
                };
                let items: Vec<&Object> = items.iter().filter(kept).collect();
                Object::Array(items.into_iter().map(|item| self.copy(item)).collect())
            }
            Object::Dictionary(dict) => Object::Dictionary(self.dictionary(dict)),
            Object::Stream(stream) => {
                let mut copy = Stream::new(self.dictionary(&stream.dict), stream.content.clone());
                copy.allows_compression = stream.allows_compression;
                Object::Stream(copy)
            }
            other => other.clone(),
        }
    }

    fn dictionary(&mut self, dict: &Dictionary) -> Dictionary {
        let is = |key: &[u8], name: &[u8]| {
            dict.get(key)
                .and_then(Object::as_name)
                .is_ok_and(|n| n == name)
        };
        let (is_jump, is_signature) = (is(b"S", b"GoTo"), is(b"FT", b"Sig"));
        let mut copy = Dictionary::new();
        for (key, value) in dict.iter() {
            let value = match key.as_slice() {
                // Belong to parts of the old file that are not copied.
                b"StructParent" | b"StructParents" | b"PieceInfo" | b"Thumb" | b"Length" => {
                    continue;
                }
                // A signature is only valid for the file it was made for.
                b"V" if is_signature => continue,
                b"Dest" => self.place(value),
                b"D" if is_jump => self.place(value),
                _ => self.copy(value),
            };
            copy.set(key.clone(), value);
        }
        copy
    }

    /// The target of a link, by page instead of by name.
    fn place(&mut self, place: &Object) -> Object {
        let named = match self.source.dereference(place) {
            Ok((_, Object::String(name, _) | Object::Name(name))) => self.places.get(name).cloned(),
            _ => Some(place.clone()),
        };
        named.map_or(Object::Null, |place| self.copy(&place))
    }

    /// Copies the bookmarks of the document, except those that lead to pages that are left out.
    fn all_bookmarks(&mut self) -> Vec<ObjectId> {
        let source = self.source;
        let outlines = source
            .catalog()
            .and_then(|c| c.get_deref(b"Outlines", source));
        match outlines.and_then(Object::as_dict) {
            Ok(outlines) => self.bookmarks(outlines, &mut HashSet::new(), 0),
            Err(_) => Vec::new(),
        }
    }

    /// Copies one level of bookmarks and everything below it.
    fn bookmarks(
        &mut self,
        parent: &Dictionary,
        seen: &mut HashSet<ObjectId>,
        depth: usize,
    ) -> Vec<ObjectId> {
        let mut copies = Vec::new();
        let mut next = parent.get(b"First").and_then(Object::as_reference);
        while let Ok(id) = next
            && depth < MAX_DEPTH
            && seen.insert(id)
            && let Ok(item) = self.source.get_dictionary(id)
        {
            next = item.get(b"Next").and_then(Object::as_reference);
            let children = self.bookmarks(item, seen, depth + 1);
            let leads_nowhere = !self.gone.is_empty() && !self.leads_to_page(item);
            if leads_nowhere && children.is_empty() {
                continue;
            }
            let mut copy = Dictionary::new();
            for key in ["Title", "C", "F", "Dest", "A"] {
                if let Ok(value) = item.get(key.as_bytes()) {
                    let value = match key {
                        "Dest" | "A" if leads_nowhere => continue,
                        "Dest" => self.place(value),
                        _ => self.copy(value),
                    };
                    copy.set(key, value);
                }
            }
            let copy = self.target.add_object(copy);
            link_bookmarks(self.target, copy, &children);
            copies.push(copy);
        }
        copies
    }

    /// Whether a bookmark leads to a page that is copied, or out of the document.
    fn leads_to_page(&self, item: &Dictionary) -> bool {
        let action = item.get_deref(b"A", self.source).and_then(Object::as_dict);
        let place = match (item.get(b"Dest"), action) {
            (Ok(place), _) => place,
            (_, Ok(action)) => match action.get(b"D") {
                Ok(place) => place,
                Err(_) => return true,
            },
            _ => return false,
        };
        let place = match self.source.dereference(place) {
            Ok((_, Object::String(name, _) | Object::Name(name))) => self.places.get(name),
            Ok((_, place)) => Some(place),
            Err(_) => None,
        };
        let page = place.and_then(|place| place.as_array().ok()?.first()?.as_reference().ok());
        page.is_some_and(|page| self.ids.contains_key(&page))
    }

    /// Copies everything that was only mentioned so far.
    fn finish(&mut self) {
        while let Some(id) = self.queue.pop() {
            if let Ok(object) = self.source.get_object(id) {
                let copy = self.copy(object);
                self.target.objects.insert(self.ids[&id], copy);
            }
        }
    }
}

fn copy_pages(
    copier: &mut Copier,
    pages: &[(ObjectId, u16)],
    page_tree: ObjectId,
    copies: &mut Vec<Object>,
) {
    let source = copier.source;
    // Pages that are left out can have pictures that all pages have access to.
    let lean = !copier.gone.is_empty();
    let mut used = HashSet::new();
    for &(page, turn) in pages {
        let Ok(dict) = source.get_dictionary(page) else {
            continue;
        };
        let mut dict = dict.clone();
        for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            if let Some(value) = inherited(source, page, key.as_bytes()) {
                dict.set(key, value);
            }
        }
        if !dict.has(b"MediaBox") {
            dict.set("MediaBox", LETTER.map(Object::from).to_vec());
        }
        if turn != 0 {
            let before = dict.get_deref(b"Rotate", source).and_then(Object::as_float);
            let turn = before.unwrap_or(0.0) as i64 + turn as i64;
            dict.set("Rotate", turn.rem_euclid(360));
        }
        if lean && let Some(resources) = lean_resources(source, page, &dict) {
            dict.set("Resources", resources);
        }
        dict.remove(b"Parent");
        dict.remove(b"B");
        let mut copy = copier.dictionary(&dict);
        copy.set("Parent", page_tree);
        // Some files show the same page twice.
        let id = if used.insert(page) {
            copier.ids[&page]
        } else {
            copier.target.new_object_id()
        };
        copier.target.objects.insert(id, copy.into());
        copies.push(id.into());
    }
}

/// Copies the form and the layers, then everything that is still missing.
fn copy_extras(
    mut copier: Copier,
    pages: &[(ObjectId, u16)],
    form: &mut Dictionary,
    fields: &mut Vec<Object>,
    field_names: &mut HashSet<String>,
    layers: &mut Option<Dictionary>,
) {
    let source = copier.source;
    let entry = |dict: &'_ Dictionary, key: &[u8]| {
        dict.get_deref(key, source)
            .and_then(Object::as_dict)
            .ok()
            .cloned()
    };
    let catalog = source.catalog().cloned().unwrap_or_default();
    let mut added = Vec::new();
    if let Some(old) = entry(&catalog, b"AcroForm") {
        let shown = shown_on(source, pages);
        let roots = references(source, old.get(b"Fields").ok());
        let mut seen = HashSet::new();
        for root in roots {
            if mark_fields(source, root, &shown, &mut copier.gone, &mut seen, 0)
                && let Object::Reference(copy) = copier.reference(root)
            {
                added.push(copy);
            }
        }
        for key in ["DR", "DA", "Q", "NeedAppearances"] {
            if !added.is_empty()
                && !form.has(key.as_bytes())
                && let Ok(value) = old.get(key.as_bytes())
            {
                form.set(key, copier.copy(value));
            }
        }
    }
    if let Some(old) = entry(&catalog, b"OCProperties") {
        let layers = layers.get_or_insert_with(|| dictionary! { "D" => Dictionary::new() });
        append(&mut copier, layers, &old, "OCGs");
        if let (Some(old), Ok(Object::Dictionary(new))) = (entry(&old, b"D"), layers.get_mut(b"D"))
        {
            for key in ["ON", "OFF", "Order", "Locked", "RBGroups", "AS"] {
                append(&mut copier, new, &old, key);
            }
            if !new.has(b"BaseState")
                && let Ok(state) = old.get(b"BaseState")
            {
                new.set("BaseState", state.clone());
            }
        }
    }
    copier.finish();

    // Two fields with the same name would always show the same text.
    for id in added {
        let Ok(field) = copier.target.get_dictionary_mut(id) else {
            continue;
        };
        let name = field
            .get(b"T")
            .and_then(decode_text_string)
            .unwrap_or_default();
        let mut unique = name.clone();
        let mut n = 2;
        while !field_names.insert(unique.clone()) {
            unique = format!("{name} {n}");
            n += 1;
        }
        if unique != name {
            field.set("T", text_string(&unique));
        }
        fields.push(id.into());
    }
}

/// Adds the list `key` of `from` to the end of the one in `to`.
fn append(copier: &mut Copier, to: &mut Dictionary, from: &Dictionary, key: &str) {
    let Ok(more) = from
        .get_deref(key.as_bytes(), copier.source)
        .and_then(Object::as_array)
    else {
        return;
    };
    let more: Vec<Object> = more.iter().map(|item| copier.copy(item)).collect();
    match to.get_mut(key.as_bytes()) {
        Ok(Object::Array(list)) => list.extend(more),
        _ => to.set(key, more),
    }
}

/// Finds out whether a form field can be seen on one of the pages, and marks it as gone if not.
fn mark_fields(
    source: &Document,
    field: ObjectId,
    shown: &HashSet<ObjectId>,
    gone: &mut HashSet<ObjectId>,
    seen: &mut HashSet<ObjectId>,
    depth: usize,
) -> bool {
    if depth > MAX_DEPTH || !seen.insert(field) {
        return false;
    }
    let Ok(dict) = source.get_dictionary(field) else {
        return false;
    };
    let mut visible = shown.contains(&field);
    for kid in references(source, dict.get(b"Kids").ok()) {
        visible |= mark_fields(source, kid, shown, gone, seen, depth + 1);
    }
    if !visible {
        gone.insert(field);
    }
    visible
}

fn references(doc: &Document, list: Option<&Object>) -> Vec<ObjectId> {
    let list = list
        .and_then(|list| doc.dereference(list).ok())
        .and_then(|(_, list)| list.as_array().ok());
    list.into_iter()
        .flatten()
        .filter_map(|item| item.as_reference().ok())
        .collect()
}

/// Everything that sits on one of the pages.
fn shown_on(doc: &Document, pages: &[(ObjectId, u16)]) -> HashSet<ObjectId> {
    let on_page = |&(page, _): &(ObjectId, u16)| annotations(doc, page);
    pages.iter().flat_map(on_page).collect()
}

/// Links, form fields and notes on a page.
fn annotations(doc: &Document, page: ObjectId) -> Vec<ObjectId> {
    references(
        doc,
        doc.get_dictionary(page)
            .ok()
            .and_then(|page| page.get(b"Annots").ok()),
    )
}

/// Pages can take settings from the group they are in.
pub fn inherited(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut node = doc.get_dictionary(page).ok()?;
    for _ in 0..MAX_DEPTH {
        if let Ok(value) = node.get(key)
            && !doc.dereference(value).ok()?.1.is_null()
        {
            return Some(value.clone());
        }
        node = node.get_deref(b"Parent", doc).ok()?.as_dict().ok()?;
    }
    None
}

/// Many programs give every page access to all pictures of the document. This finds the ones that
/// the page really shows. Returns `None` if that is not certain.
fn lean_resources(doc: &Document, page: ObjectId, dict: &Dictionary) -> Option<Dictionary> {
    let mut resources = dict
        .get_deref(b"Resources", doc)
        .ok()?
        .as_dict()
        .ok()?
        .clone();
    let pictures = resources
        .get_deref(b"XObject", doc)
        .ok()?
        .as_dict()
        .ok()?
        .clone();
    let content = doc
        .get_page_content_with_limit(page, lopdf::DEFAULT_MAX_DECOMPRESSED_SIZE)
        .ok()?;
    let content = Content::decode_strict(&content).ok()?;
    let mut lean = Dictionary::new();
    for operation in content.operations.iter().filter(|o| o.operator == "Do") {
        let name = operation.operands.first()?.as_name().ok()?;
        let picture = pictures.get(name).ok()?;
        let stream = doc.dereference(picture).ok()?.1.as_stream().ok()?;
        // Old files have drawings that use the pictures of the page.
        let is_form = stream.dict.get(b"Subtype").and_then(Object::as_name).ok()? == b"Form";
        if is_form && !stream.dict.has(b"Resources") {
            return None;
        }
        lean.set(name.to_vec(), picture.clone());
    }
    // The same goes for fonts whose letters are little drawings.
    if let Ok(fonts) = resources.get_deref(b"Font", doc).and_then(Object::as_dict) {
        for (_, font) in fonts.iter() {
            let font = doc.dereference(font).ok()?.1.as_dict().ok()?;
            let drawn = font
                .get(b"Subtype")
                .and_then(Object::as_name)
                .is_ok_and(|t| t == b"Type3");
            if drawn && !font.has(b"Resources") {
                return None;
            }
        }
    }
    resources.set("XObject", lean);
    Some(resources)
}

fn named_places(doc: &Document) -> HashMap<Vec<u8>, Object> {
    fn target(doc: &Document, value: &Object) -> Option<Object> {
        match doc.dereference(value).ok()?.1 {
            Object::Dictionary(dict) => Some(Object::Array(
                dict.get_deref(b"D", doc).ok()?.as_array().ok()?.clone(),
            )),
            place @ Object::Array(_) => Some(place.clone()),
            _ => None,
        }
    }
    fn walk(
        doc: &Document,
        node: &Dictionary,
        places: &mut HashMap<Vec<u8>, Object>,
        depth: usize,
    ) {
        if let Ok(names) = node.get_deref(b"Names", doc).and_then(Object::as_array) {
            for pair in names.as_chunks::<2>().0 {
                if let (Ok((_, Object::String(name, _))), Some(place)) =
                    (doc.dereference(&pair[0]), target(doc, &pair[1]))
                {
                    places.insert(name.clone(), place);
                }
            }
        }
        if depth < MAX_DEPTH
            && let Ok(kids) = node.get_deref(b"Kids", doc).and_then(Object::as_array)
        {
            for kid in kids {
                if let Ok((_, Object::Dictionary(kid))) = doc.dereference(kid) {
                    walk(doc, kid, places, depth + 1);
                }
            }
        }
    }
    let mut places = HashMap::new();
    let Ok(catalog) = doc.catalog() else {
        return places;
    };
    // PDF 1.1 had a plain list, later versions have a tree.
    if let Ok(old) = catalog.get_deref(b"Dests", doc).and_then(Object::as_dict) {
        for (name, value) in old.iter() {
            places.extend(target(doc, value).map(|place| (name.clone(), place)));
        }
    }
    let tree = catalog.get_deref(b"Names", doc).and_then(Object::as_dict);
    if let Ok(tree) = tree
        .and_then(|names| names.get_deref(b"Dests", doc))
        .and_then(Object::as_dict)
    {
        walk(doc, tree, &mut places, 0);
    }
    places
}

/// Puts closed bookmarks below another one.
fn link_bookmarks(doc: &mut Document, parent: ObjectId, children: &[ObjectId]) {
    let (Some(&first), Some(&last)) = (children.first(), children.last()) else {
        return;
    };
    for (i, &child) in children.iter().enumerate() {
        let Ok(dict) = doc.get_dictionary_mut(child) else {
            continue;
        };
        dict.set("Parent", parent);
        if i > 0 {
            dict.set("Prev", children[i - 1]);
        }
        if let Some(&next) = children.get(i + 1) {
            dict.set("Next", next);
        }
    }
    if let Ok(dict) = doc.get_dictionary_mut(parent) {
        dict.set("First", first);
        dict.set("Last", last);
        dict.set("Count", -(children.len() as i64));
    }
}

/// How to place a picture so that it stands upright. Moves the corners of a 1x1 square.
fn turn(orientation: Orientation) -> [f64; 6] {
    match orientation {
        Orientation::NoTransforms => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        Orientation::Rotate90 => [0.0, -1.0, 1.0, 0.0, 0.0, 1.0],
        Orientation::Rotate180 => [-1.0, 0.0, 0.0, -1.0, 1.0, 1.0],
        Orientation::Rotate270 => [0.0, 1.0, -1.0, 0.0, 1.0, 0.0],
        Orientation::FlipHorizontal => [-1.0, 0.0, 0.0, 1.0, 1.0, 0.0],
        Orientation::FlipVertical => [1.0, 0.0, 0.0, -1.0, 0.0, 1.0],
        Orientation::Rotate90FlipH => [0.0, -1.0, -1.0, 0.0, 1.0, 1.0],
        Orientation::Rotate270FlipH => [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
    }
}

/// Separates the colors from the transparency, if there is any.
fn split_alpha(image: DynamicImage) -> (DynamicImage, Option<GrayImage>) {
    let (width, height) = (image.width(), image.height());
    let gray = |bytes: Vec<u8>| GrayImage::from_raw(width, height, bytes).unwrap();
    let (colors, alpha) = match image {
        DynamicImage::ImageLumaA8(image) => {
            let (colors, alpha) = image.pixels().map(|p| (p.0[0], p.0[1])).unzip();
            (gray(colors).into(), gray(alpha))
        }
        DynamicImage::ImageRgba8(image) => {
            let alpha = image.pixels().map(|p| p.0[3]).collect();
            let colors = image
                .pixels()
                .flat_map(|p| [p.0[0], p.0[1], p.0[2]])
                .collect();
            (
                RgbImage::from_raw(width, height, colors).unwrap().into(),
                gray(alpha),
            )
        }
        other => return (other, None),
    };
    let see_through = alpha.as_raw().iter().any(|&a| a < 255);
    (colors, see_through.then_some(alpha))
}

/// Packs a gray or color picture without losing anything. The caller sets the color space.
pub fn lossless(image: &DynamicImage) -> Result<Stream> {
    // PNG and PDF pack pixels in the same way, so this takes the inside of a PNG.
    let png = images::encode_png(image, None)?;
    let mut data = Vec::with_capacity(png.len());
    let mut rest = &png[8..];
    while let Some((head, tail)) = rest.split_at_checked(8) {
        let length = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        if &head[4..] == b"IDAT" {
            data.extend_from_slice(&tail[..length]);
        }
        // Skips the checksum too.
        rest = &tail[length + 4..];
    }
    let channels = if image.color().has_color() { 3 } else { 1 };
    Ok(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => image.width(),
            "Height" => image.height(),
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
            "DecodeParms" => dictionary! {
                "Predictor" => 15,
                "Colors" => channels,
                "BitsPerComponent" => 8,
                "Columns" => image.width(),
            },
        },
        data,
    ))
}
