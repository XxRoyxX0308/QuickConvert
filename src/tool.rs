//! The six things ConvertDesk can do, and which files each of them takes.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Pdf,
    Image,
}

pub const PDF_TYPES: &[&str] = &["pdf"];
pub const IMAGE_TYPES: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "bmp", "gif", "tif", "tiff", "jfif",
];

impl Kind {
    pub fn of(path: &Path) -> Option<Kind> {
        let ending = path.extension()?.to_str()?.to_ascii_lowercase();
        [Kind::Pdf, Kind::Image]
            .into_iter()
            .find(|kind| kind.types().contains(&ending.as_str()))
    }

    pub fn types(self) -> &'static [&'static str] {
        match self {
            Kind::Pdf => PDF_TYPES,
            Kind::Image => IMAGE_TYPES,
        }
    }

    /// "1 PDF", "3 images"
    pub fn count(self, n: usize) -> String {
        let name = match self {
            Kind::Pdf => "PDF",
            Kind::Image => "image",
        };
        if n == 1 {
            format!("1 {name}")
        } else {
            format!("{n} {name}s")
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Merge,
    Split,
    Compress,
    PdfToImages,
    ImagesToPdf,
    ConvertImages,
}

impl Tool {
    pub const ALL: [Tool; 6] = [
        Tool::Merge,
        Tool::Split,
        Tool::Compress,
        Tool::PdfToImages,
        Tool::ImagesToPdf,
        Tool::ConvertImages,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tool::Merge => "Merge PDF",
            Tool::Split => "Split PDF",
            Tool::Compress => "Compress PDF",
            Tool::PdfToImages => "PDF to images",
            Tool::ImagesToPdf => "Images to PDF",
            Tool::ConvertImages => "Convert images",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Tool::Merge => "Join several PDFs into one, in the order you like.",
            Tool::Split => "Take out the pages you need, or save every page on its own.",
            Tool::Compress => "Make a PDF smaller, so it is easier to send.",
            Tool::PdfToImages => "Save every page as a JPG or PNG image.",
            Tool::ImagesToPdf => "Put photos and scans together in one PDF.",
            Tool::ConvertImages => "Turn WebP, PNG, TIFF and others into JPG or PNG.",
        }
    }

    pub fn takes(self) -> Kind {
        match self {
            Tool::Merge | Tool::Split | Tool::Compress | Tool::PdfToImages => Kind::Pdf,
            Tool::ImagesToPdf | Tool::ConvertImages => Kind::Image,
        }
    }

    /// Split works on one file at a time, everything else on any number.
    pub fn takes_many(self) -> bool {
        self != Tool::Split
    }

    /// Whether the order of the files changes the result.
    pub fn ordered(self) -> bool {
        matches!(self, Tool::Merge | Tool::ImagesToPdf)
    }
}

/// Sorts names the way File Explorer does: "page 2" comes before "page 10".
pub fn sort_naturally(paths: &mut [PathBuf]) {
    paths.sort_by_cached_key(|path| {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let mut parts: Vec<(String, u128)> = vec![(String::new(), 0)];
        let mut in_number = false;
        for c in name.chars() {
            if let Some(digit) = c.to_digit(10) {
                let last = parts.last_mut().unwrap();
                last.1 = last.1.saturating_mul(10).saturating_add(digit as u128);
                in_number = true;
            } else {
                if std::mem::take(&mut in_number) {
                    parts.push((String::new(), 0));
                }
                parts.last_mut().unwrap().0.push(c);
            }
        }
        (parts, name)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(Kind::of(Path::new("a/Report.PDF")), Some(Kind::Pdf));
        assert_eq!(Kind::of(Path::new("photo.JPeG")), Some(Kind::Image));
        assert_eq!(Kind::of(Path::new("notes.txt")), None);
        assert_eq!(Kind::of(Path::new("pdf")), None);
        assert_eq!(Kind::Pdf.count(1), "1 PDF");
        assert_eq!(Kind::Image.count(3), "3 images");
    }

    #[test]
    fn numbers_sort_by_value() {
        let mut names: Vec<PathBuf> = [
            "page 10.png",
            "Page 2.png",
            "b.png",
            "page 1.png",
            "a 1 10.png",
            "a 1 9.png",
        ]
        .map(PathBuf::from)
        .into();
        sort_naturally(&mut names);
        let names: Vec<_> = names.iter().map(|p| p.to_str().unwrap()).collect();
        assert_eq!(
            names,
            [
                "a 1 9.png",
                "a 1 10.png",
                "b.png",
                "page 1.png",
                "Page 2.png",
                "page 10.png"
            ]
        );
    }
}
