//! Text on pages: which font has which letter, where every letter goes, and how the letters get
//! into a PDF. The window lays text out in the same way, so that it looks the same there.

use crate::Result;
use crate::render::windows_font;
use harfrust::font::Blob;
use harfrust::{Buffer, Font, GlyphId, ShapeOptions, ShaperFont};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;
use subsetter::GlyphRemapper;
use unicode_segmentation::UnicodeSegmentation;

/// Files and names of the fonts. The first one that has a letter is used. They all come with
/// Windows, and may be put into documents.
pub const FONTS: [(&str, &str); 6] = [
    ("segoeui.ttf", "SegoeUI"),
    ("msjh.ttc", "MicrosoftJhengHeiRegular"),
    ("msyh.ttc", "MicrosoftYaHei"),
    ("YuGothR.ttc", "YuGothic-Regular"),
    ("malgun.ttf", "MalgunGothic"),
    ("seguisym.ttf", "SegoeUISymbol"),
];

static LOADED: LazyLock<[Option<Font>; FONTS.len()]> = LazyLock::new(|| {
    FONTS.map(|(file, _)| {
        let bytes = windows_font(file)?;
        Font::new(Blob::from(bytes), 0)
    })
});

fn has(font: usize, letter: char) -> bool {
    let Some(font) = &LOADED[font] else {
        return false;
    };
    font.charmap().map_unicode(letter).is_some()
}

/// Joins letters and picks their variant, but does not need a picture in the font.
fn is_invisible(letter: char) -> bool {
    matches!(letter, '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}')
}

/// The first font that has all parts of a letter, such as its accents.
fn font_for(cluster: &str) -> Option<usize> {
    let has_all = |&font: &usize| cluster.chars().all(|c| is_invisible(c) || has(font, c));
    let first = cluster.chars().next()?;
    (0..FONTS.len())
        .find(has_all)
        .or_else(|| (0..FONTS.len()).find(|&font| has(font, first)))
}

/// Takes out what cannot be written. Also returns the letters that no font has.
pub fn writable(text: &str) -> (String, String) {
    let (mut good, mut missing) = (String::new(), String::new());
    for cluster in text.replace('\t', "    ").graphemes(true) {
        match cluster {
            "\r\n" | "\n" => good.push('\n'),
            _ if cluster.chars().any(char::is_control) => {}
            _ if font_for(cluster).is_some() => good += cluster,
            _ => missing += cluster,
        }
    }
    (good, missing)
}

/// How high the letters reach above their line, and how far it is to the next line, for text of
/// size 1.
pub fn line_metrics() -> (f32, f32) {
    static METRICS: LazyLock<(f32, f32)> = LazyLock::new(|| {
        let metrics = LOADED[0].as_ref().map(Font::metrics);
        let line = metrics.and_then(|metrics| Some((metrics.h_line()?, metrics.units_per_em)));
        let Some((line, units)) = line else {
            return (1.0, 1.3);
        };
        let [up, down, gap] =
            [line.ascender, line.descender, line.line_gap].map(|n| n.to_f32() / units as f32);
        (up, up - down + gap)
    });
    *METRICS
}

/// Width and height of a text, for size 1.
pub fn measure(text: &str) -> (f32, f32) {
    let lines = text.split('\n');
    let height = lines.clone().count() as f32 * line_metrics().1;
    let widths = lines.map(|line| lay_out(line).1);
    (widths.fold(0.0, f32::max), height)
}

/// A letter in its place, for text of size 1.
struct Placed<'a> {
    font: usize,
    glyph: u16,
    x: f32,
    /// How far it is moved up, like an accent.
    up: f32,
    /// The part of the text that it stands for. Empty for further pieces of the same letter.
    text: &'a str,
}

/// Places the letters of one line. Also returns its width.
fn lay_out(line: &str) -> (Vec<Placed<'_>>, f32) {
    let mut runs: Vec<(usize, std::ops::Range<usize>)> = Vec::new();
    for (start, cluster) in line.grapheme_indices(true) {
        let font = font_for(cluster).unwrap_or(0);
        let end = start + cluster.len();
        match runs.last_mut() {
            Some((last, range)) if *last == font => range.end = end,
            _ => runs.push((font, start..end)),
        }
    }
    let mut letters = Vec::new();
    let mut x = 0.0;
    for (index, range) in runs {
        let Some(font) = &LOADED[index] else { continue };
        let text = &line[range];
        let mut buffer = Buffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        if harfrust::shape(&ShaperFont::new(font), &mut buffer, ShapeOptions::new()).is_err() {
            continue;
        }
        let scale = 1.0 / font.units_per_em() as f32;
        let infos = buffer.glyph_infos();
        let starts: BTreeSet<usize> = infos.iter().map(|info| info.cluster as usize).collect();
        let mut last = None;
        for (info, place) in infos.iter().zip(buffer.glyph_positions()) {
            let start = info.cluster as usize;
            let end = starts.range(start + 1..).next().copied();
            let is_new = last.replace(start) != Some(start);
            letters.push(Placed {
                font: index,
                glyph: u16::try_from(info.glyph_id).unwrap_or(0),
                x: x + place.x_offset as f32 * scale,
                up: place.y_offset as f32 * scale,
                text: if is_new {
                    &text[start..end.unwrap_or(text.len())]
                } else {
                    ""
                },
            });
            x += place.x_advance as f32 * scale;
        }
    }
    (letters, x)
}

/// The letters that a new PDF needs.
#[derive(Default)]
pub struct Letters {
    used: BTreeMap<usize, Used>,
}

struct Used {
    id: ObjectId,
    glyphs: GlyphRemapper,
    /// What the letters mean, for copying and searching. By their new number.
    texts: BTreeMap<u16, String>,
}

impl Letters {
    /// Makes the commands that write a text. They work in a space where y grows downwards, and
    /// the upper left corner of the text is at 0, 0. The fonts they need are added to `fonts`.
    pub fn write(
        &mut self,
        doc: &mut Document,
        text: &str,
        size: f32,
        fonts: &mut Dictionary,
    ) -> String {
        let (ascent, line_height) = line_metrics();
        let mut commands = "BT".to_owned();
        for (row, line) in text.split('\n').enumerate() {
            let y = (ascent + row as f32 * line_height) * size;
            let (letters, _) = lay_out(line);
            // Neighbors with the same font and height go into one command.
            for run in letters.chunk_by(|a, b| a.font == b.font && a.up == b.up) {
                let Some(font) = &LOADED[run[0].font] else {
                    continue;
                };
                let used = self.used.entry(run[0].font).or_insert_with(|| Used {
                    id: doc.new_object_id(),
                    glyphs: GlyphRemapper::new(),
                    texts: BTreeMap::new(),
                });
                let name = format!("F{}", run[0].font);
                fonts.set(name.as_str(), used.id);
                let (x, y) = (run[0].x * size, y - run[0].up * size);
                commands += &format!(" /{name} {size} Tf 1 0 0 -1 {x} {y} Tm [");
                for (i, letter) in run.iter().enumerate() {
                    let glyph = used.glyphs.remap(letter.glyph);
                    if !letter.text.is_empty() {
                        let text = || letter.text.to_owned();
                        used.texts.entry(glyph).or_insert_with(text);
                    }
                    commands += &format!("<{glyph:04X}>");
                    // Some pairs of letters are closer together than usual.
                    if let Some(next) = run.get(i + 1) {
                        let usual = letter.x + width(font, letter.glyph);
                        let closer = ((usual - next.x) * 1000.0).round();
                        if closer != 0.0 {
                            commands += &format!("{closer}");
                        }
                    }
                }
                commands += "] TJ";
            }
        }
        commands + " ET"
    }

    /// Adds the fonts, with nothing but the letters that are used.
    pub fn finish(self, doc: &mut Document) -> Result<()> {
        for (index, used) in self.used {
            let (file, name) = FONTS[index];
            let (Some(font), Some(bytes)) = (&LOADED[index], windows_font(file)) else {
                continue;
            };
            let small = subsetter::subset(bytes, 0, &used.glyphs)
                .map_err(|error| format!("The font {name} cannot be used: {error}"))?;
            let mut hasher = DefaultHasher::new();
            used.glyphs.hash(&mut hasher);
            let mut number = hasher.finish();
            let mut tag = || {
                let letter = (b'A' + (number % 26) as u8) as char;
                number /= 26;
                letter
            };
            let name = format!("{}+{name}", String::from_iter([(); 6].map(|()| tag())));

            let metrics = font.metrics();
            let units = |value: f32| value * 1000.0 / metrics.units_per_em as f32;
            let (up, down) = metrics.h_line().map_or((1000.0, -300.0), |line| {
                (
                    units(line.ascender.to_f32()),
                    units(line.descender.to_f32()),
                )
            });
            let capital = metrics
                .cap_height
                .map_or(700.0, |height| units(height.to_f32()));
            let widths: Vec<Object> = used
                .glyphs
                .remapped_gids()
                .map(|glyph| (width(font, glyph) * 1000.0).into())
                .collect();
            // All of these fonts have TrueType outlines.
            let length = small.len() as i64;
            let file = doc.add_object(Stream::new(dictionary! { "Length1" => length }, small));
            let descriptor = doc.add_object(dictionary! {
                "Type" => "FontDescriptor",
                "FontName" => name.as_str(),
                "Flags" => 4,
                "FontBBox" => vec![0.into(), down.into(), 1000.into(), up.into()],
                "ItalicAngle" => 0,
                "Ascent" => up,
                "Descent" => down,
                "CapHeight" => capital,
                "StemV" => 80,
                "FontFile2" => file,
            });
            let text = |text| Object::String(Vec::from(text), StringFormat::Literal);
            let inner = doc.add_object(dictionary! {
                "Type" => "Font",
                "Subtype" => "CIDFontType2",
                "BaseFont" => name.as_str(),
                "CIDSystemInfo" => dictionary! {
                    "Registry" => text("Adobe"), "Ordering" => text("Identity"), "Supplement" => 0,
                },
                "FontDescriptor" => descriptor,
                "CIDToGIDMap" => "Identity",
                "W" => vec![0.into(), widths.into()],
            });
            let meaning = Stream::new(Dictionary::new(), meaning(&used.texts).into_bytes());
            let meaning = doc.add_object(meaning);
            doc.set_object(
                used.id,
                dictionary! {
                    "Type" => "Font",
                    "Subtype" => "Type0",
                    "BaseFont" => name.as_str(),
                    "Encoding" => "Identity-H",
                    "DescendantFonts" => vec![inner.into()],
                    "ToUnicode" => meaning,
                },
            );
        }
        Ok(())
    }
}

/// How far the next letter usually is, for size 1.
fn width(font: &Font, glyph: u16) -> f32 {
    font.glyph_metrics().h_advance(GlyphId::new(glyph as u32)) / font.units_per_em() as f32
}

/// A table that says which text the letters stand for.
fn meaning(texts: &BTreeMap<u16, String>) -> String {
    let mut table = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def /CMapType 2 def\n\
         1 begincodespacerange <0000> <FFFF> endcodespacerange\n"
        .to_owned();
    let texts: Vec<_> = texts.iter().collect();
    // A block cannot have more than 100 lines.
    for block in texts.chunks(100) {
        table += &format!("{} beginbfchar\n", block.len());
        for (glyph, text) in block {
            let text: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
            table += &format!("<{glyph:04X}> <{text}>\n");
        }
        table += "endbfchar\n";
    }
    table + "endcmap CMapName currentdict /CMap defineresource pop end end"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_without_a_font_are_left_out() {
        let all = "Tom \u{5831}\u{544a}\r\n\u{4eec}\t\u{3042}\u{d55c}\u{2713}";
        let (good, missing) = writable(&format!("{all}\u{7}\u{f0000}"));
        assert_eq!(
            good,
            "Tom \u{5831}\u{544a}\n\u{4eec}    \u{3042}\u{d55c}\u{2713}"
        );
        assert_eq!(missing, "\u{f0000}");
    }

    #[test]
    fn letters_have_their_place() {
        let (one, height) = measure("W");
        let (two, same_height) = measure("WW");
        assert!((two - 2.0 * one).abs() < 0.01 && height == same_height);
        assert_eq!(measure("W\nW\n"), (one, 3.0 * height));
        // "AV" is closer together than its letters alone.
        assert!(measure("AV").0 < measure("A").0 + measure("V").0 - 0.01);
        let (letters, _) = lay_out("a\u{5831}b");
        let fonts: Vec<usize> = letters.iter().map(|letter| letter.font).collect();
        assert_eq!(fonts, [0, 1, 0]);
    }
}
