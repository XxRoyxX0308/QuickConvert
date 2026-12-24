//! The things QuickConvert can do, and which files each of them takes.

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

/// "2 PDFs and 1 image"
pub fn count_files<'a>(paths: impl IntoIterator<Item = &'a Path>) -> String {
    let kinds: Vec<Kind> = paths.into_iter().filter_map(Kind::of).collect();
    let count = |kind| kinds.iter().filter(|&&k| k == kind).count();
    let parts: Vec<String> = [Kind::Pdf, Kind::Image]
        .into_iter()
        .filter(|&kind| count(kind) > 0)
        .map(|kind| kind.count(count(kind)))
        .collect();
    parts.join(" and ")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    /// The main tool, which can do most of what the others do.
    Edit,
    Merge,
    Split,
    Compress,
    Unlock,
    PdfToImages,
    ImagesToPdf,
    ConvertImages,
}

impl Tool {
    pub const ALL: [Tool; 8] = [
        Tool::Edit,
        Tool::Merge,
        Tool::Split,
        Tool::Compress,
        Tool::Unlock,
        Tool::PdfToImages,
        Tool::ImagesToPdf,
        Tool::ConvertImages,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tool::Edit => "Edit PDF",
            Tool::Merge => "Merge PDF",
            Tool::Split => "Split PDF",
            Tool::Compress => "Compress PDF",
            Tool::Unlock => "Unlock PDF",
            Tool::PdfToImages => "PDF to images",
            Tool::ImagesToPdf => "Images to PDF",
            Tool::ConvertImages => "Convert images",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Tool::Edit => "Everything for PDFs in one place.",
            Tool::Merge => "Join PDFs and images into one PDF.",
            Tool::Split => "Cut a PDF up, or take pages out.",
            Tool::Compress => "Make a PDF smaller, so it is easier to send.",
            Tool::Unlock => "Save a copy that opens without the password.",
            Tool::PdfToImages => "Save every page as a JPG or PNG.",
            Tool::ImagesToPdf => "Put photos and scans in one PDF.",
            Tool::ConvertImages => "Turn WebP, PNG, TIFF and others into JPG or PNG.",
        }
    }

    pub fn takes(self) -> &'static [Kind] {
        match self {
            Tool::Edit | Tool::Merge => &[Kind::Pdf, Kind::Image],
            Tool::Split | Tool::Compress | Tool::Unlock | Tool::PdfToImages => &[Kind::Pdf],
            Tool::ImagesToPdf | Tool::ConvertImages => &[Kind::Image],
        }
    }

    pub fn accepts(self, path: &Path) -> bool {
        Kind::of(path).is_some_and(|kind| self.takes().contains(&kind))
    }

    /// One file is split at a time, everything else works with any number.
    pub fn takes_many(self) -> bool {
        self != Tool::Split
    }

    /// Whether the pages of the files are shown, instead of a list of the files.
    pub fn shows_pages(self) -> bool {
        matches!(self, Tool::Edit | Tool::Split)
    }

    /// Whether the files are put together, so that one file can be there twice.
    pub fn joins(self) -> bool {
        matches!(self, Tool::Edit | Tool::Merge | Tool::ImagesToPdf)
    }

    /// Whether the order of the files in the list changes the result.
    pub fn ordered(self) -> bool {
        self.joins() && !self.shows_pages()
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
        let files = ["a.png", "b.pdf", "c.txt", "d.pdf"].map(Path::new);
        assert_eq!(count_files(files), "2 PDFs and 1 image");
        assert!(Tool::Merge.accepts(files[0]) && !Tool::Unlock.accepts(files[0]));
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
