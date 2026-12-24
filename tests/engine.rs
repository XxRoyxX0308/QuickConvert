//! Runs every tool on real files and looks at the results.

mod common;

use common::*;
use image::{DynamicImage, RgbImage};
use lopdf::{Document, Object, Stream, decode_text_string, dictionary};
use quickconvert::compress::Level;
use quickconvert::images::{self, Format};
use quickconvert::job::{Input, Outcome, Progress, Running, Split, Task, run};
use quickconvert::marks::{self, Mark, Photo};
use quickconvert::pdf::{PageEdit, Paper};
use quickconvert::render::{Cache, Pages};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn go(task: Task, files: &[PathBuf], folder: &Path) -> quickconvert::Result<Outcome> {
    go_with(task, files, "", folder)
}

/// The same with a password for all files.
fn go_with(
    task: Task,
    files: &[PathBuf],
    password: &str,
    folder: &Path,
) -> quickconvert::Result<Outcome> {
    let input = |path: &PathBuf| Input {
        path: path.clone(),
        password: password.to_owned(),
        pdf: None,
    };
    let files: Vec<Input> = files.iter().map(input).collect();
    run(&task, &files, folder, &Progress::default())
}

/// A page of a file, both counted from 0, and how far to turn it.
fn edit(file: usize, page: usize, turn: u16) -> PageEdit {
    PageEdit {
        file,
        page,
        turn,
        marks: Vec::new(),
    }
}

/// Puts pages into one PDF, without anything else.
fn put_together(pages: Vec<PageEdit>) -> Task {
    Task::Edit {
        pages,
        split: None,
        level: None,
    }
}

fn open(path: &Path) -> Pages {
    Pages::open(path, "").unwrap()
}

/// The color of every page, away from its text and picture.
fn page_colors(path: &Path) -> Vec<[u8; 3]> {
    let pages = open(path);
    (0..pages.count())
        .map(|i| {
            pages
                .draw(i, 0.2, &Cache::new())
                .unwrap()
                .get_pixel(30, 40)
                .0
        })
        .collect()
}

fn assert_colors(path: &Path, expected: &[[u8; 3]]) {
    let colors = page_colors(path);
    let same =
        colors.len() == expected.len() && colors.iter().zip(expected).all(|(&a, &b)| close(a, b));
    assert!(same, "{colors:?} instead of {expected:?}");
}

/// Everything that is written in a file, unpacked.
fn all_text(path: &Path) -> String {
    let doc = Document::load(path).unwrap();
    let mut text = String::new();
    for object in doc.objects.values() {
        match object {
            Object::Stream(s) => {
                let content = s.get_plain_content().unwrap_or_default();
                text += &format!("{:?} {}\n", s.dict, String::from_utf8_lossy(&content));
            }
            other => text += &format!("{other:?}\n"),
        }
    }
    text
}

/// Titles of the bookmarks, with two spaces for every level, and the page they lead to. That is
/// `None` for mere headings, and for places that are called by a name.
fn bookmarks(doc: &Document) -> Vec<(String, Option<usize>)> {
    fn walk(
        doc: &Document,
        parent: &lopdf::Dictionary,
        depth: usize,
        list: &mut Vec<(String, Option<usize>)>,
    ) {
        let pages: Vec<_> = doc.page_iter().collect();
        let mut next = parent.get(b"First").ok().cloned();
        while let Some(id) = next {
            let item = doc.get_dictionary(id.as_reference().unwrap()).unwrap();
            let title = decode_text_string(item.get(b"Title").unwrap()).unwrap();
            let place = item.get(b"Dest").and_then(Object::as_array).ok();
            let target = place.map(|place| place[0].as_reference().unwrap());
            let page = target.map(|id| pages.iter().position(|&page| page == id).unwrap());
            list.push((format!("{}{title}", "  ".repeat(depth)), page));
            walk(doc, item, depth + 1, list);
            next = item.get(b"Next").ok().cloned();
        }
    }
    let mut list = Vec::new();
    if let Ok(outlines) = doc.catalog().unwrap().get_deref(b"Outlines", doc) {
        walk(doc, outlines.as_dict().unwrap(), 0, &mut list);
    }
    list
}

/// The page that the link on `page` leads to.
fn link_target(doc: &Document, page: usize) -> Option<usize> {
    let pages: Vec<_> = doc.page_iter().collect();
    let notes = doc.get_page_annotations(pages[page]).unwrap();
    let link = notes
        .iter()
        .find(|n| n.get(b"Subtype").unwrap().as_name().unwrap() == b"Link")
        .unwrap();
    let place = link
        .get(b"A")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"D")
        .unwrap()
        .as_array()
        .unwrap();
    let target = place[0].as_reference().ok()?;
    Some(pages.iter().position(|&page| page == target).unwrap())
}

fn field_names(doc: &Document) -> Vec<String> {
    let form = doc
        .catalog()
        .unwrap()
        .get_deref(b"AcroForm", doc)
        .unwrap()
        .as_dict()
        .unwrap();
    let fields = form.get_deref(b"Fields", doc).unwrap().as_array().unwrap();
    let name = |field: &Object| {
        let field = doc.dereference(field).unwrap().1.as_dict().unwrap();
        decode_text_string(field.get(b"T").unwrap()).unwrap()
    };
    fields.iter().map(name).collect()
}

#[test]
fn merge_keeps_pages_links_bookmarks_and_forms() {
    let dir = folder("merge");
    let (a, b) = (dir.join("\u{5831}\u{544a} a.pdf"), dir.join("b.pdf"));
    report(&a, "a", &[RED, GREEN, BLUE]);
    report(&b, "b", &[BLUE, RED]);
    let outcome = go(Task::Merge, &[a.clone(), b.clone(), a], &dir).unwrap();

    let file = dir.join("\u{5831}\u{544a} a merged.pdf");
    assert_eq!(outcome.files, std::slice::from_ref(&file));
    assert_colors(&file, &[RED, GREEN, BLUE, BLUE, RED, RED, GREEN, BLUE]);
    let doc = Document::load(&file).unwrap();
    let chapter = "  \u{7b2c}\u{4e00}\u{7ae0}";
    let expected = [
        ("\u{5831}\u{544a} a", 0),
        (chapter, 0),
        ("    The end", 2),
        ("b", 3),
        (chapter, 3),
        ("    The end", 4),
        ("\u{5831}\u{544a} a", 5),
        (chapter, 5),
        ("    The end", 7),
    ];
    let found = bookmarks(&doc);
    let found: Vec<(&str, usize)> = found
        .iter()
        .map(|(title, page)| (title.as_str(), page.unwrap()))
        .collect();
    assert_eq!(found, expected);
    let links: Vec<_> = (0..8).map(|page| link_target(&doc, page)).collect();
    assert_eq!(links, [2, 2, 2, 4, 4, 7, 7, 7].map(Some));
    assert_eq!(
        field_names(&doc),
        [
            "field0", "field1", "field2", "field0 2", "field1 2", "field0 3", "field1 3",
            "field2 2"
        ]
    );
}

#[test]
fn taken_pages_bring_nothing_else_along() {
    let dir = folder("take");
    let file = dir.join("r.pdf");
    report(&file, "r", &[RED, GREEN, BLUE, RED]);
    let outcome = go(Task::TakeOut(vec![1, 3]), std::slice::from_ref(&file), &dir).unwrap();
    assert_eq!(outcome.files, [dir.join("r pages 2, 4.pdf")]);
    assert_colors(&outcome.files[0], &[GREEN, RED]);

    let text = all_text(&outcome.files[0]);
    for (page, stays) in [(0, false), (1, true), (2, false), (3, true)] {
        assert_eq!(
            text.contains(&format!("Secret {page}")),
            stays,
            "text of page {page}"
        );
        assert_eq!(
            text.contains(&format!("Typed {page}")),
            stays,
            "field of page {page}"
        );
        assert_eq!(
            text.contains(&format!("/Width {}", 20 + page)),
            stays,
            "picture of page {page}"
        );
    }
    let doc = Document::load(&outcome.files[0]).unwrap();
    assert_eq!(field_names(&doc), ["field1", "field3"]);
    assert_eq!(link_target(&doc, 0), Some(1));

    // The link goes to a page that is not there any more.
    let outcome = go(Task::TakeOut(vec![0]), &[file], &dir).unwrap();
    assert_eq!(outcome.files, [dir.join("r page 1.pdf")]);
    assert_eq!(
        link_target(&Document::load(&outcome.files[0]).unwrap(), 0),
        None
    );
}

#[test]
fn pages_are_moved_and_turned() {
    let dir = folder("edit");
    let file = dir.join("r.pdf");
    report(&file, "r", &[RED, GREEN, BLUE]);
    let pages = vec![edit(0, 2, 90), edit(0, 0, 0), edit(0, 1, 270)];
    let outcome = go(put_together(pages), &[file], &dir).unwrap();
    let edited = outcome.files[0].clone();
    assert_eq!(edited, dir.join("r edited.pdf"));
    let sizes: Vec<_> = (0..3).map(|i| open(&edited).size(i)).collect();
    assert_eq!(sizes, [(400.0, 300.0), (300.0, 400.0), (400.0, 300.0)]);
    // The black square moves from the lower left to the upper left corner, or to the lower right.
    let black = |page: usize, x: u32, y: u32| {
        let image = open(&edited).draw(page, 1.0, &Cache::new()).unwrap();
        close(image.get_pixel(x, y).0, [0, 0, 0])
    };
    assert!(black(0, 30, 30) && black(1, 30, 370) && black(2, 370, 270));

    let doc = Document::load(&edited).unwrap();
    let chapter = "\u{7b2c}\u{4e00}\u{7ae0}".to_owned();
    let the_end = "  The end".to_owned();
    let expected = [(chapter.clone(), Some(1)), (the_end.clone(), Some(0))];
    assert_eq!(bookmarks(&doc), expected);
    assert_eq!([0, 1, 2].map(|page| link_target(&doc, page)), [Some(0); 3]);

    // Turning adds to what is there already.
    let pages = vec![edit(0, 2, 270), edit(0, 0, 180)];
    let outcome = go(put_together(pages), &[edited], &dir).unwrap();
    let twice = &outcome.files[0];
    assert_eq!(twice, &dir.join("r edited edited.pdf"));
    assert_colors(twice, &[GREEN, BLUE]);
    assert_eq!(open(twice).size(0), (300.0, 400.0));
    // The chapter was about a page that is gone, so it is only a heading now.
    let doc = Document::load(twice).unwrap();
    assert_eq!(bookmarks(&doc), [(chapter, None), (the_end, Some(1))]);
}

#[test]
fn images_can_be_merged_with_pdfs() {
    let dir = folder("mixed");
    let (scan, pdf, phone) = (
        dir.join("signature.png"),
        dir.join("contract.pdf"),
        dir.join("id.jpg"),
    );
    three_colors(600, 800).save(&scan).unwrap();
    report(&pdf, "contract", &[RED, GREEN]);
    turned_jpg(&phone, &three_colors(800, 500), 1);
    let outcome = go(Task::Merge, &[scan.clone(), pdf, phone], &dir).unwrap();
    let merged = &outcome.files[0];
    assert_eq!(merged, &dir.join("signature merged.pdf"));
    // The images get pages like those of the PDF, lying or standing.
    let pages = open(merged);
    let sizes: Vec<_> = (0..pages.count()).map(|i| pages.size(i)).collect();
    let (standing, lying) = ((300.0, 400.0), (400.0, 300.0));
    assert_eq!(sizes, [standing, standing, standing, lying]);
    let titles: Vec<_> = bookmarks(&Document::load(merged).unwrap());
    let outer: Vec<_> = titles
        .iter()
        .filter(|(title, _)| !title.starts_with(' '))
        .collect();
    let expected = [("signature", 0), ("contract", 1), ("id", 3)];
    assert!(
        outer
            .iter()
            .zip(expected)
            .all(|(a, b)| (a.0.as_str(), a.1.unwrap()) == b),
        "{outer:?}"
    );
    // Without any PDF, the pages are A4.
    let outcome = go(Task::Merge, &[scan.clone(), scan], &dir).unwrap();
    assert_eq!(open(&outcome.files[0]).size(1), (595.0, 842.0));
}

#[test]
fn locked_files_work_with_their_password() {
    let dir = folder("locked");
    let file = dir.join("r.pdf");
    report(&file, "r", &[RED, GREEN]);
    for kind in [Lock::Rc4, Lock::Aes128, Lock::Aes256] {
        let locked = dir.join(format!("{kind:?}.pdf"));
        lock(&file, &locked, "sesame 123", kind);
        let locked = std::slice::from_ref(&locked);
        for wrong in ["", "Sesame 123"] {
            let error = go_with(Task::Unlock, locked, wrong, &dir).unwrap_err();
            assert!(
                error.contains("locked with a password"),
                "{kind:?}: {error}"
            );
        }
        for password in ["sesame 123", "owner"] {
            let outcome = go_with(Task::Unlock, locked, password, &dir).unwrap();
            assert_eq!(outcome.files.len(), 1, "{kind:?} {password}");
            let unlocked = &outcome.files[0];
            assert!(
                !std::fs::read(unlocked)
                    .unwrap()
                    .windows(8)
                    .any(|w| w == b"/Encrypt")
            );
            assert_colors(unlocked, &[RED, GREEN]);
            // Nothing gets lost.
            let doc = Document::load(unlocked).unwrap();
            assert_eq!(bookmarks(&doc).len(), 2);
            assert_eq!(field_names(&doc), ["field0", "field1"]);
            assert!(all_text(unlocked).contains("Typed 1 in r"));
        }
        // All other tools can use the file as well, and say that the result is open.
        for task in [
            Task::Merge,
            put_together(vec![edit(0, 1, 0)]),
            Task::TakeOut(vec![1]),
            Task::Split(Split::EveryPage),
        ] {
            let outcome = go_with(task.clone(), locked, "sesame 123", &dir).unwrap();
            assert_eq!(
                outcome.notes,
                ["What you saved opens without a password."],
                "{task:?}"
            );
            open(&outcome.files[0]);
        }
        let task = Task::PdfToImages(Format::Jpg, 72);
        assert!(
            go_with(task, locked, "sesame 123", &dir)
                .unwrap()
                .notes
                .is_empty()
        );
    }
    // Everyone can open this one, but its owner does not allow everything.
    let restricted = dir.join("restricted.pdf");
    lock(&file, &restricted, "", Lock::Aes128);
    let outcome = go(Task::Unlock, &[restricted, file], &dir).unwrap();
    assert_eq!(outcome.files, [dir.join("restricted unlocked.pdf")]);
    assert_eq!(outcome.notes, ["r.pdf is not locked."]);
}

#[test]
fn every_page_gets_its_own_file() {
    let dir = folder("every");
    let file = dir.join("r.pdf");
    let colors: Vec<[u8; 3]> = [RED, GREEN, BLUE].into_iter().cycle().take(11).collect();
    report(&file, "r", &colors);
    let outcome = go(Task::Split(Split::EveryPage), &[file], &dir).unwrap();
    assert_eq!(names(&dir), ["r pages", "r.pdf"]);
    assert_eq!(outcome.files.len(), 11);
    assert_eq!(outcome.files[8], dir.join("r pages").join("r page 09.pdf"));
    for (file, color) in outcome.files.iter().zip(colors) {
        assert_colors(file, &[color]);
    }
}

#[test]
fn a_pdf_is_cut_into_parts() {
    let dir = folder("parts");
    let file = dir.join("r.pdf");
    report(&file, "r", &[RED, GREEN, BLUE, RED, GREEN]);
    let outcome = go(Task::Split(Split::At(vec![1, 4])), &[file], &dir).unwrap();
    let part = |n| dir.join("r parts").join(format!("r part {n}.pdf"));
    assert_eq!(outcome.files, [part(1), part(2), part(3)]);
    assert_colors(&part(1), &[RED]);
    assert_colors(&part(2), &[GREEN, BLUE, RED]);
    assert_colors(&part(3), &[GREEN]);
    // Nothing of the other parts is hidden inside.
    let text = all_text(&part(2));
    assert!(text.contains("Secret 1") && text.contains("Secret 3"));
    assert!(!text.contains("Secret 0") && !text.contains("Secret 4"));
}

#[test]
fn pages_of_several_files_are_put_together() {
    let dir = folder("together");
    let (a, b, c) = (dir.join("a.pdf"), dir.join("b.pdf"), dir.join("c.pdf"));
    report(&a, "a", &[RED, GREEN]);
    report(&b, "b", &[BLUE, RED, GREEN]);
    report(&c, "c", &[WHITE]);
    // Pages of the files take turns, and one file is not used at all.
    let pages = vec![edit(1, 0, 0), edit(0, 1, 90), edit(1, 2, 0), edit(0, 0, 0)];
    let files = [a, b, c];
    let outcome = go(put_together(pages.clone()), &files, &dir).unwrap();
    let new = &outcome.files[0];
    assert_eq!(new, &dir.join("b edited.pdf"));
    assert_colors(new, &[BLUE, GREEN, GREEN, RED]);
    assert_eq!(open(new).size(1), (400.0, 300.0));
    let text = all_text(new);
    assert!(text.contains("Secret 2 of b") && !text.contains("Secret 1 of b"));
    assert!(!text.contains(" of c"));
    let doc = Document::load(new).unwrap();
    let outer: Vec<_> = bookmarks(&doc)
        .into_iter()
        .filter(|(title, _)| !title.starts_with(' '))
        .collect();
    let expected = [("b".to_owned(), Some(0)), ("a".to_owned(), Some(1))];
    assert_eq!(outer, expected);
    // Links still lead to the last page of their own file, which is there in both cases.
    let links: Vec<_> = (0..4).map(|page| link_target(&doc, page)).collect();
    assert_eq!(links, [Some(2), Some(1), Some(2), Some(1)]);
    assert_eq!(
        field_names(&doc),
        ["field0", "field2", "field0 2", "field1"]
    );

    // The same with splitting.
    let task = Task::Edit {
        pages,
        split: Some(Split::At(vec![3])),
        level: None,
    };
    let outcome = go(task, &files, &dir).unwrap();
    assert_colors(&outcome.files[0], &[BLUE, GREEN, GREEN]);
    assert_colors(&outcome.files[1], &[RED]);
    assert_eq!(outcome.files[1], dir.join("b parts").join("b part 2.pdf"));
}

#[test]
fn edited_pages_can_be_compressed() {
    let dir = folder("edit and compress");
    let (scan, plain) = (dir.join("scan.pdf"), dir.join("plain.pdf"));
    let content = "q 400 0 0 300 50 450 cm /Photo Do Q";
    let picture = jpg_stream(&photo(2400, 1800));
    page_with(&scan, content, vec![("Photo", picture)]);
    page_with(&plain, "0 0 9 9 re f", vec![]);
    let task = |file| Task::Edit {
        pages: vec![edit(file, 0, 0)],
        split: None,
        level: Some(Level::Balanced),
    };
    let files = [scan.clone(), plain];
    let outcome = go(task(0), &files, &dir).unwrap();
    let new = &outcome.files[0];
    let (before, after) = outcome.sizes.unwrap();
    assert!(after == size(new) && after * 5 < before, "{before} {after}");
    assert!(before.abs_diff(size(&scan)) < 2000);
    assert!(difference(&scan, new) < 8.0);
    // The file is saved even if there is nothing to gain.
    let outcome = go(task(1), &files, &dir).unwrap();
    assert_eq!(outcome.files, [dir.join("plain edited.pdf")]);
    assert_eq!(outcome.notes, ["There was nothing to make smaller."]);
}

fn line(points: &[(f32, f32)], width: f32, color: [u8; 3], marker: bool) -> Arc<Mark> {
    Arc::new(Mark::Line(marks::Line {
        points: points.iter().map(|&at| at.into()).collect(),
        width,
        color,
        marker,
    }))
}

fn text(text: &str, size: f32, corner: (f32, f32), turn: u16) -> Arc<Mark> {
    Arc::new(Mark::Text(marks::Text {
        text: text.to_owned(),
        size,
        color: [0; 3],
        corner: corner.into(),
        turn,
    }))
}

fn image(photo: &Arc<Photo>, corner: (f32, f32), size: (f32, f32), turn: u16) -> Arc<Mark> {
    Arc::new(Mark::Image(marks::Image {
        photo: photo.clone(),
        size: size.into(),
        corner: corner.into(),
        turn,
    }))
}

/// Pages that are turned by themselves, or show only a part of their paper.
fn odd_pages(path: &Path) {
    let mut doc = Document::with_version("1.5");
    let tree = doc.new_object_id();
    let mut pages: Vec<Object> = Vec::new();
    for turn in [0, 90, 180, -90, 0] {
        // Leaves everything twice as big and moved, and closes more than it opens.
        let content = b"Q q 2 0 0 2 30 30 cm 0.5 g 0 0 1 1 re f".to_vec();
        let content = doc.add_object(Stream::new(dictionary! {}, content));
        let mut page = dictionary! {
            "Type" => "Page", "Parent" => tree, "Contents" => content, "Rotate" => turn,
            "MediaBox" => vec![0.into(), 0.into(), 400.into(), 600.into()],
        };
        if pages.len() == 4 {
            // Corners can be in any order, and reach over the edge of the paper.
            let area = vec![350.into(), 700.into(), 50.into(), 100.into()];
            page.set("CropBox", area);
        }
        pages.push(doc.add_object(page).into());
    }
    let count = pages.len() as i64;
    let kids = dictionary! { "Type" => "Pages", "Kids" => pages, "Count" => count };
    doc.set_object(tree, kids);
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    doc.trailer.set("Root", catalog);
    doc.save(path).unwrap();
}

#[test]
fn marks_are_where_they_were_put() {
    let dir = folder("marks");
    let file = dir.join("odd.pdf");
    odd_pages(&file);
    let picture = dir.join("photo.jpg");
    // Upright, this one is 100 x 200, with red on top.
    turned_jpg(&picture, &three_colors(200, 100), 6);
    let photo = Arc::new(Photo::read(&std::fs::read(&picture).unwrap()).unwrap());
    assert_eq!((photo.size.x, photo.size.y), (100.0, 200.0));

    let sizes = [(400.0, 600.0), (600.0, 400.0), (400.0, 600.0)];
    let sizes = [&sizes[..], &[(600.0, 400.0), (300.0, 500.0)]].concat();
    for turn in [0, 90, 180, 270] {
        let marks = vec![
            line(&[(20.0, 20.0), (120.0, 20.0)], 10.0, BLUE, false),
            line(&[(20.0, 60.0)], 12.0, GREEN, false),
            image(&photo, (40.0, 100.0), (50.0, 100.0), 0),
            // Turned to the right, so it goes to the left of its corner.
            image(&photo, (280.0, 100.0), (50.0, 100.0), 90),
        ];
        let pages = (0..5).map(|page| PageEdit {
            marks: marks.clone(),
            ..edit(0, page, turn)
        });
        let task = put_together(pages.collect());
        let outcome = go(task, std::slice::from_ref(&file), &dir).unwrap();
        let new = open(&outcome.files[0]);
        for (page, &(width, height)) in sizes.iter().enumerate() {
            let name = format!("page {page} turned by {turn}");
            assert_eq!(open(&file).size(page), (width, height), "{name}");
            let drawn = new.draw(page, 1.0, &Cache::new()).unwrap();
            // Turns it back, to look at it as it was when the marks were made.
            let drawn = match turn {
                90 => image::imageops::rotate270(&drawn),
                180 => image::imageops::rotate180(&drawn),
                270 => image::imageops::rotate90(&drawn),
                _ => drawn,
            };
            assert_eq!(drawn.dimensions(), (width as u32, height as u32), "{name}");
            for (x, y, color) in [
                (70, 20, BLUE),
                (18, 20, BLUE),
                (70, 30, WHITE),
                (20, 60, GREEN),
                (65, 120, RED),
                (55, 180, BLUE),
                (80, 180, GREEN),
                (260, 125, RED),
                (200, 110, BLUE),
                (200, 140, GREEN),
                (230, 160, WHITE),
            ] {
                let found = drawn.get_pixel(x, y).0;
                assert!(close(found, color), "{name}: {found:?} at {x}, {y}");
            }
        }
        // One picture is enough for all pages.
        let doc = Document::load(&outcome.files[0]).unwrap();
        let original = std::fs::read(&picture).unwrap();
        let same = |o: &&Object| o.as_stream().is_ok_and(|s| s.content == original);
        assert_eq!(doc.objects.values().filter(same).count(), 1);
    }
}

#[test]
fn markers_let_the_page_shine_through() {
    let dir = folder("marker");
    let file = dir.join("r.pdf");
    page_with(&file, "0 g 100 700 50 50 re f", vec![]);
    let yellow = [255, 235, 90];
    let marks = vec![line(&[(50.0, 117.0), (250.0, 117.0)], 30.0, yellow, true)];
    let task = put_together(vec![PageEdit {
        marks,
        ..edit(0, 0, 0)
    }]);
    let outcome = go(task, &[file], &dir).unwrap();
    let drawn = open(&outcome.files[0]).draw(0, 1.0, &Cache::new()).unwrap();
    let at = |x, y| drawn.get_pixel(x, y).0;
    assert!(close(at(80, 117), yellow) && close(at(120, 117), [0; 3]));
    // Its ends are straight.
    assert!(close(at(46, 117), WHITE) && close(at(52, 104), yellow));
}

#[test]
fn form_fields_do_not_hide_marks() {
    let dir = folder("fields");
    let file = dir.join("form.pdf");
    page_with(&file, "", vec![]);
    let mut doc = Document::load(&file).unwrap();
    // A field with a white background, from 100, 600 to 300, 700. Its drawing is half as big, and
    // starts somewhere else.
    let look = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![5.into(), 5.into(), 105.into(), 55.into()],
        },
        b"1 g 5 5 100 50 re f 0 1 0 rg 5 5 10 10 re f".to_vec(),
    );
    let look = doc.add_object(look);
    let field = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "F" => 4,
        "T" => Object::string_literal("name"),
        "Rect" => vec![100.into(), 600.into(), 300.into(), 700.into()],
        "AP" => dictionary! { "N" => look },
    });
    let mut other = doc.get_dictionary(field).unwrap().clone();
    other.set("T", Object::string_literal("other"));
    other.set("Rect", vec![100.into(), 100.into(), 300.into(), 200.into()]);
    let other = doc.add_object(other);
    let page = doc.page_iter().next().unwrap();
    let page = doc.get_dictionary_mut(page).unwrap();
    page.set("Annots", vec![field.into(), other.into()]);
    page.set("Rotate", 90);
    let form = dictionary! { "Fields" => vec![field.into(), other.into()] };
    doc.catalog_mut().unwrap().set("AcroForm", form);
    doc.save(&file).unwrap();
    // The page is turned, so the field goes from 600, 100 to 700, 300, and this line crosses it.
    let marks = vec![line(&[(650.0, 50.0), (650.0, 350.0)], 20.0, RED, false)];
    let task = put_together(vec![PageEdit {
        marks,
        ..edit(0, 0, 0)
    }]);
    let outcome = go(task, &[file], &dir).unwrap();
    let new = open(&outcome.files[0]);
    let drawn = new.draw(0, 1.0, &Cache::new()).unwrap();
    for (x, y, color) in [
        (650, 70, RED),
        (650, 200, RED),
        (650, 330, RED),
        (680, 200, WHITE),
        (610, 110, [0, 255, 0]),
        (110, 110, [0, 255, 0]),
    ] {
        let found = drawn.get_pixel(x, y).0;
        assert!(close(found, color), "{found:?} at {x}, {y}");
    }
    // Other programs draw fields last, whatever comes after them. So this one is a part of the page
    // now, and only the other one can still be filled in.
    let doc = Document::load(&outcome.files[0]).unwrap();
    assert_eq!(field_names(&doc), ["other"]);
}

#[test]
fn written_text_can_be_read_again() {
    let dir = folder("text");
    let file = dir.join("r.pdf");
    page_with(&file, "", vec![]);
    let words = "Hello AVATAR (1)\n\u{5831}\u{544a} \u{4eec} \u{3042}\u{d55c} \u{2713}";
    let marks = vec![
        text(words, 40.0, (50.0, 100.0), 0),
        text("Hello", 40.0, (500.0, 400.0), 90),
    ];
    let task = |marks: &[Arc<Mark>], pages| {
        let page = PageEdit {
            marks: marks.to_vec(),
            ..edit(0, 0, 0)
        };
        put_together(vec![page; pages])
    };
    let outcome = go(task(&marks, 1), std::slice::from_ref(&file), &dir).unwrap();
    let new = &outcome.files[0];
    let drawn = open(new).draw(0, 1.0, &Cache::new()).unwrap();
    drawn.save(dir.join("text.png")).unwrap();
    let ink = |x1: u32, y1: u32, x2: u32, y2: u32| {
        let dark = (x1..x2).flat_map(|x| (y1..y2).map(move |y| (x, y)));
        dark.filter(|&(x, y)| drawn.get_pixel(x, y).0[0] < 128)
            .count()
    };
    // Everything is inside the box that the window shows.
    let frame = marks[0].frame();
    let (right, bottom) = (50 + frame.size.x as u32, 100 + frame.size.y as u32);
    assert!(ink(50, 100, right, bottom) > 1500);
    assert_eq!(ink(0, 0, 595, 100) + ink(0, 100, 48, 842), 0);
    assert_eq!(ink(right + 2, 100, 440, 842) + ink(0, bottom, 440, 842), 0);
    let frame = marks[1].frame();
    let left = 500 - frame.size.y as u32;
    assert!(ink(left, 400, 500, 400 + frame.size.x as u32 + 2) > 300);

    // The words are in the file as text, in a font of its own.
    let doc = Document::load(new).unwrap();
    let read = doc.extract_text(&[1]).unwrap_or_default();
    eprintln!("{read:?}");
    let all = all_text(new);
    for letter in ["0048", "5831", "544A", "4EEC", "3042", "D55C", "2713"] {
        assert!(all.contains(&format!("<{letter}>")), "{letter} is missing");
    }
    assert!(all.contains("+SegoeUI") && all.contains("+MicrosoftJhengHeiRegular"));
    assert!(size(new) < 60_000, "{} bytes", size(new));
    // More text with the same letters hardly makes it bigger.
    let outcome = go(task(&marks, 20), &[file], &dir).unwrap();
    assert!(size(&outcome.files[0]) < size(new) + 20_000);
}

/// Average difference between two pictures of the same page.
fn difference(a: &Path, b: &Path) -> f64 {
    let draw = |path| open(path).draw(0, 1.0, &Cache::new()).unwrap();
    let (a, b) = (draw(a), draw(b));
    assert_eq!(a.dimensions(), b.dimensions());
    let sum: u64 = a
        .as_raw()
        .iter()
        .zip(b.as_raw())
        .map(|(a, b)| a.abs_diff(*b) as u64)
        .sum();
    sum as f64 / a.as_raw().len() as f64
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).unwrap().len()
}

#[test]
fn compressing_shrinks_photos_and_keeps_the_look() {
    let dir = folder("compress");
    let file = dir.join("scan.pdf");
    // The same photo twice, and the bigger one counts: 400 points are 833 pixels at 150 dpi.
    let content = "q 400 0 0 300 50 450 cm /Photo Do Q q 80 0 0 60 50 50 cm /Photo Do Q";
    page_with(
        &file,
        content,
        vec![("Photo", jpg_stream(&photo(2400, 1800)))],
    );
    let mut sizes = vec![size(&file)];
    for (level, width) in [
        (Level::Light, 1222),
        (Level::Balanced, 833),
        (Level::Strong, 533),
    ] {
        let outcome = go(Task::Compress(level), std::slice::from_ref(&file), &dir).unwrap();
        let new = &outcome.files[0];
        assert!(
            all_text(new).contains(&format!("/Width {width}")),
            "{level:?}"
        );
        assert!(
            difference(&file, new) < 8.0,
            "{level:?} differs by {}",
            difference(&file, new)
        );
        assert_eq!(outcome.sizes, Some((sizes[0], size(new))));
        sizes.push(size(new));
    }
    assert!(sizes.is_sorted_by(|a, b| a > b), "{sizes:?}");
    assert!(sizes[2] * 5 < sizes[0], "{sizes:?}");
}

#[test]
fn compressing_understands_other_kinds_of_pictures() {
    let dir = folder("kinds");
    let file = dir.join("kinds.pdf");
    let image = photo(1200, 1200);
    let raw = |space: Object, bytes: Vec<u8>| {
        Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => 1200, "Height" => 1200,
                "ColorSpace" => space, "BitsPerComponent" => 8,
            },
            bytes,
        )
    };
    // See-through towards the right.
    let mask: Vec<u8> = (0..1200 * 1200)
        .map(|i| (255 - i % 1200 * 255 / 1200) as u8)
        .collect();
    let mut faded = raw("DeviceRGB".into(), image.as_raw().clone());
    faded.dict.set("SMask", raw("DeviceGray".into(), mask));
    let gray = DynamicImage::from(image.clone()).into_luma8().into_raw();
    // Four colors, in wide stripes.
    let palette = [RED, GREEN, BLUE, WHITE].concat();
    let indexed = vec![
        "Indexed".into(),
        "DeviceRGB".into(),
        3.into(),
        Object::String(palette, lopdf::StringFormat::Hexadecimal),
    ];
    let stripes = (0..1200 * 1200).map(|i| (i % 1200 / 300) as u8).collect();
    // Black and white are swapped, so this one must stay as it is.
    let mut negative = raw("DeviceGray".into(), gray.clone());
    negative.dict.set("Decode", vec![1.into(), 0.into()]);
    page_with(
        &file,
        "0.2 0.6 0.9 rg 0 0 595 842 re f \
         q 250 0 0 250 20 550 cm /Faded Do Q q 250 0 0 250 300 550 cm /Gray Do Q \
         q 250 0 0 250 20 250 cm /Stripes Do Q q 250 0 0 250 300 250 cm /Negative Do Q",
        vec![
            ("Faded", faded),
            ("Gray", raw("DeviceGray".into(), gray)),
            ("Stripes", raw(indexed.into(), stripes)),
            ("Negative", negative),
        ],
    );
    let outcome = go(
        Task::Compress(Level::Balanced),
        std::slice::from_ref(&file),
        &dir,
    )
    .unwrap();
    let new = &outcome.files[0];
    assert!(
        difference(&file, new) < 3.0,
        "differs by {}",
        difference(&file, new)
    );
    assert!(size(new) * 3 < size(&file));
}

#[test]
fn a_color_list_made_of_itself_is_left_alone() {
    let dir = folder("circle");
    let file = dir.join("circle.pdf");
    let picture = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 9, "Height" => 9,
            "ColorSpace" => Object::Reference((900, 0)), "BitsPerComponent" => 8,
        },
        vec![0; 81],
    );
    page_with(&file, "/P Do", vec![("P", picture)]);
    let mut doc = Document::load(&file).unwrap();
    let list = vec![
        "Indexed".into(),
        Object::Reference((900, 0)),
        0.into(),
        Object::string_literal("abc"),
    ];
    doc.set_object((900, 0), list);
    doc.save(&file).unwrap();
    assert!(go(Task::Compress(Level::Strong), &[file], &dir).is_ok());
}

#[test]
fn small_files_are_not_compressed_again() {
    let dir = folder("small");
    let file = dir.join("r.pdf");
    page_with(&file, "0 0 10 10 re f", vec![]);
    let bytes = go(Task::Merge, std::slice::from_ref(&file), &dir).unwrap();
    let merged = bytes.files[0].clone();
    let outcome = go(Task::Compress(Level::Strong), &[merged], &dir).unwrap();
    assert_eq!(outcome.files, Vec::<PathBuf>::new());
    assert!(
        outcome.notes[0].contains("already small"),
        "{:?}",
        outcome.notes
    );
    assert_eq!(outcome.sizes, None);
}

#[test]
fn pages_become_pictures() {
    let dir = folder("pictures");
    let (a, b) = (dir.join("a.pdf"), dir.join("b.pdf"));
    report(&a, "a", &[RED, GREEN]);
    report(&b, "b", &[BLUE]);
    let outcome = go(
        Task::PdfToImages(Format::Png, 144),
        &[a.clone(), b.clone()],
        &dir,
    )
    .unwrap();
    assert_eq!(
        names(&dir.join("a images")),
        ["a page 1.png", "a page 2.png", "b.png"]
    );
    for (file, color) in outcome.files.iter().zip([RED, GREEN, BLUE]) {
        let image = image::open(file).unwrap().into_rgb8();
        assert_eq!(image.dimensions(), (600, 800));
        assert!(close(image.get_pixel(300, 400).0, color));
        // The black picture in the lower left corner.
        assert!(close(image.get_pixel(60, 740).0, [0, 0, 0]));
    }
    // A single page does not need a folder.
    let outcome = go(Task::PdfToImages(Format::Jpg, 72), &[b], &dir).unwrap();
    assert_eq!(outcome.files, [dir.join("b.jpg")]);
    assert_eq!(
        image::image_dimensions(&outcome.files[0]).unwrap(),
        (300, 400)
    );
}

/// Draws the page that has one picture, cut to where the picture is.
fn draw_cut(path: &Path, page: usize) -> RgbImage {
    let image = open(path).draw(page, 1.0, &Cache::new()).unwrap();
    let inked = |p: &image::Rgb<u8>| !close(p.0, WHITE);
    let (mut x1, mut y1, mut x2, mut y2) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, _) in image.enumerate_pixels().filter(|(_, _, p)| inked(p)) {
        (x1, y1, x2, y2) = (x1.min(x), y1.min(y), x2.max(x), y2.max(y));
    }
    image::imageops::crop_imm(&image, x1, y1, x2 - x1 + 1, y2 - y1 + 1).to_image()
}

#[test]
fn photos_stand_upright_in_the_pdf() {
    let dir = folder("upright");
    let image = three_colors(320, 200);
    let files: Vec<PathBuf> = (1..=8)
        .map(|turn| dir.join(format!("photo {turn}.jpg")))
        .collect();
    for (file, turn) in files.iter().zip(1..) {
        turned_jpg(file, &image, turn);
    }
    let outcome = go(Task::ImagesToPdf(Paper::Picture, false), &files, &dir).unwrap();
    assert_eq!(outcome.files, [dir.join("photo 1.pdf")]);
    let pages = open(&outcome.files[0]);
    for (page, turn) in (1..=8).enumerate() {
        let mut upright = DynamicImage::from(image.clone());
        upright.apply_orientation(image::metadata::Orientation::from_exif(turn).unwrap());
        let upright = upright.into_rgb8();
        let drawn = pages.draw(page, 1.0, &Cache::new()).unwrap();
        assert_eq!(drawn.dimensions(), upright.dimensions(), "turn {turn}");
        for (x, y) in [(0.2, 0.2), (0.8, 0.2), (0.2, 0.8), (0.8, 0.8)] {
            let at = |i: &RgbImage| {
                i.get_pixel(
                    (x * i.width() as f32) as u32,
                    (y * i.height() as f32) as u32,
                )
                .0
            };
            assert!(
                close(at(&drawn), at(&upright)),
                "turn {turn}, corner {x} {y}"
            );
        }
    }
    // The JPGs are inside without any change.
    let original = std::fs::read(&files[5]).unwrap();
    let doc = Document::load(&outcome.files[0]).unwrap();
    assert!(
        doc.objects
            .values()
            .any(|o| o.as_stream().is_ok_and(|s| s.content == original))
    );
}

#[test]
fn pictures_fit_on_paper() {
    let dir = folder("paper");
    let (wide, tall, clear) = (dir.join("1.webp"), dir.join("2.bmp"), dir.join("3.png"));
    three_colors(2000, 1000).save(&wide).unwrap();
    three_colors(500, 2000).save(&tall).unwrap();
    half_clear(100, 80).save(&clear).unwrap();
    let files = [wide, tall, clear];
    let outcome = go(Task::ImagesToPdf(Paper::A4, true), &files, &dir).unwrap();
    let pages = open(&outcome.files[0]);
    let sizes: Vec<_> = (0..3).map(|i| pages.size(i)).collect();
    assert_eq!(sizes, [(842.0, 595.0), (595.0, 842.0), (842.0, 595.0)]);
    // 28 points stay empty at the edge that is reached first.
    let near = |image: &RgbImage, w: u32, h: u32| {
        image.width().abs_diff(w) <= 1 && image.height().abs_diff(h) <= 1
    };
    assert!(near(&draw_cut(&outcome.files[0], 0), 786, 393));
    assert!(near(&draw_cut(&outcome.files[0], 1), 197, 786));
    // Small pictures are not blown up, and the see-through half stays white.
    assert!(near(&draw_cut(&outcome.files[0], 2), 50, 80));
}

#[test]
fn pictures_are_converted() {
    let dir = folder("convert");
    let (clear, phone, png) = (
        dir.join("clear.webp"),
        dir.join("phone.jpg"),
        dir.join("b.png"),
    );
    half_clear(100, 80).save(&clear).unwrap();
    turned_jpg(&phone, &three_colors(320, 200), 6);
    three_colors(64, 64).save(&png).unwrap();
    let files = [clear, phone, png];

    let outcome = go(Task::ConvertImages(Format::Jpg), &files, &dir).unwrap();
    assert_eq!(outcome.files, [dir.join("b.jpg"), dir.join("clear.jpg")]);
    assert_eq!(outcome.notes, ["phone.jpg is already a JPG."]);
    let image = image::open(dir.join("clear.jpg")).unwrap().into_rgb8();
    assert!(close(image.get_pixel(20, 40).0, RED) && close(image.get_pixel(80, 40).0, WHITE));

    let outcome = go(Task::ConvertImages(Format::Png), &files, &dir).unwrap();
    assert_eq!(
        outcome.files,
        [dir.join("clear.png"), dir.join("phone.png")]
    );
    let image = image::open(dir.join("clear.png")).unwrap().into_rgba8();
    assert_eq!(
        (image.get_pixel(20, 40).0[3], image.get_pixel(80, 40).0[3]),
        (255, 0)
    );
    let image = image::open(dir.join("phone.png")).unwrap().into_rgb8();
    assert_eq!(image.dimensions(), (200, 320));
    assert!(close(image.get_pixel(100, 40).0, RED) && close(image.get_pixel(20, 280).0, BLUE));
}

#[test]
fn color_profiles_are_kept() {
    let dir = folder("profile");
    let mut profile = vec![7; 200];
    profile[16..20].copy_from_slice(b"RGB ");
    let bytes = images::encode_png(&three_colors(30, 30).into(), Some(&profile)).unwrap();
    let file = dir.join("vivid.png");
    std::fs::write(&file, bytes).unwrap();
    let outcome = go(
        Task::ConvertImages(Format::Jpg),
        std::slice::from_ref(&file),
        &dir,
    )
    .unwrap();
    let picture = images::decode(&std::fs::read(&outcome.files[0]).unwrap()).unwrap();
    assert_eq!(picture.profile.as_ref(), Some(&profile));
    let outcome = go(Task::ImagesToPdf(Paper::A4, false), &[file], &dir).unwrap();
    let doc = Document::load(&outcome.files[0]).unwrap();
    let is_profile = |o: &Object| {
        o.as_stream()
            .is_ok_and(|s| s.get_plain_content().unwrap() == profile)
    };
    assert!(doc.objects.values().any(is_profile));
}

#[test]
fn existing_files_are_never_replaced() {
    let dir = folder("existing");
    let file = dir.join("a.pdf");
    report(&file, "a", &[RED, GREEN]);
    std::fs::write(dir.join("a page 1.pdf"), "mine").unwrap();
    std::fs::create_dir(dir.join("a pages")).unwrap();
    for _ in 0..2 {
        for task in [Task::TakeOut(vec![0]), Task::Split(Split::EveryPage)] {
            go(task, std::slice::from_ref(&file), &dir).unwrap();
        }
    }
    assert_eq!(
        names(&dir),
        [
            "a page 1 (2).pdf",
            "a page 1 (3).pdf",
            "a page 1.pdf",
            "a pages",
            "a pages (2)",
            "a pages (3)",
            "a.pdf"
        ]
    );
    assert_eq!(std::fs::read(dir.join("a page 1.pdf")).unwrap(), b"mine");
    assert!(names(&dir.join("a pages")).is_empty());
}

#[test]
fn locked_and_broken_files_are_explained() {
    let dir = folder("broken");
    let (good, locked, free, broken) = (
        dir.join("good.pdf"),
        dir.join("locked.pdf"),
        dir.join("open.pdf"),
        dir.join("broken.pdf"),
    );
    report(&good, "good", &[RED, GREEN]);
    lock(&good, &locked, "sesame", Lock::Aes128);
    // Only the owner password is set. Everyone can open such a file.
    lock(&good, &free, "", Lock::Rc4);
    std::fs::write(&broken, "%PDF-1.7 and then nonsense").unwrap();
    let picture = dir.join("fake.png");
    std::fs::write(&picture, "not a picture").unwrap();
    let before = names(&dir);

    let tasks = [
        Task::Merge,
        put_together(vec![edit(0, 0, 0)]),
        Task::Split(Split::EveryPage),
        Task::Unlock,
        Task::Compress(Level::Strong),
        Task::PdfToImages(Format::Jpg, 72),
    ];
    for task in &tasks {
        let error = go(task.clone(), std::slice::from_ref(&locked), &dir).unwrap_err();
        assert!(
            error.starts_with("locked.pdf") && error.contains("password"),
            "{task:?}: {error}"
        );
        let error = go(task.clone(), std::slice::from_ref(&broken), &dir).unwrap_err();
        assert!(
            error.starts_with("broken.pdf") && error.contains("damaged"),
            "{task:?}: {error}"
        );
    }
    for task in [
        Task::ConvertImages(Format::Jpg),
        Task::ImagesToPdf(Paper::A4, false),
    ] {
        let error = go(task, std::slice::from_ref(&picture), &dir).unwrap_err();
        assert!(error.starts_with("fake.png"), "{error}");
    }
    let error = go(Task::Merge, &[dir.join("nowhere.pdf")], &dir).unwrap_err();
    assert!(error.contains("no longer exists"), "{error}");
    let error = go(
        Task::Merge,
        std::slice::from_ref(&good),
        &dir.join("nowhere"),
    )
    .unwrap_err();
    assert!(error.contains("Could not save"), "{error}");
    assert_eq!(names(&dir), before);

    let outcome = go(Task::Merge, &[free, good], &dir).unwrap();
    assert_colors(&outcome.files[0], &[RED, GREEN, RED, GREEN]);
}

#[test]
fn cancelling_leaves_nothing_behind() {
    let dir = folder("cancel");
    let file = dir.join("a.pdf");
    let colors: Vec<[u8; 3]> = [RED, GREEN].into_iter().cycle().take(60).collect();
    report(&file, "a", &colors);
    for task in [
        Task::PdfToImages(Format::Png, 200),
        Task::Split(Split::EveryPage),
        Task::Merge,
    ] {
        let running = Running::start(task, vec![file.clone().into()], dir.clone(), || {});
        while running.progress.fraction() == 0.0 {
            std::thread::yield_now();
        }
        running.stop();
    }
    let left = names(&dir);
    // A job that was faster than the cancelling is allowed to keep its files.
    assert!(!left.contains(&"a images".to_owned()), "{left:?}");
}

#[test]
fn chinese_text_without_its_font_is_drawn() {
    if quickconvert::render::windows_font("msjh.ttc").is_none() {
        eprintln!("skipped, this computer has no Microsoft JhengHei");
        return;
    }
    let dir = folder("chinese");
    let file = dir.join("c.pdf");
    let mut doc = Document::with_version("1.5");
    let tree = doc.new_object_id();
    let inner = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "MingLiU",
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("CNS1"),
            "Supplement" => 0,
        },
        "DW" => 1000,
        "FontDescriptor" => dictionary! {
            "Type" => "FontDescriptor", "FontName" => "MingLiU", "Flags" => 4, "ItalicAngle" => 0,
            "Ascent" => 800, "Descent" => -200, "CapHeight" => 700, "StemV" => 80,
            "FontBBox" => vec![0.into(), (-200).into(), 1000.into(), 800.into()],
        },
    });
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "MingLiU",
        "Encoding" => "UniCNS-UCS2-H", "DescendantFonts" => vec![inner.into()],
    });
    // Two characters with many strokes, 100 points high.
    let content = b"BT /F1 100 Tf 20 50 Td <8F49 63DB> Tj ET".to_vec();
    let content = doc.add_object(Stream::new(dictionary! {}, content));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => tree, "Contents" => content,
        "MediaBox" => vec![0.into(), 0.into(), 240.into(), 160.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
    });
    doc.set_object(
        tree,
        dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 },
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    doc.trailer.set("Root", catalog);
    doc.save(&file).unwrap();

    let image = open(&file).draw(0, 1.0, &Cache::new()).unwrap();
    image.save(dir.join("c.png")).unwrap();
    // An empty box or a question mark would have far less ink.
    for (from, to) in [(20, 120), (120, 220)] {
        let dark = (from..to).flat_map(|x| (20..150).map(move |y| (x, y)));
        let ink = dark
            .filter(|&(x, y)| image.get_pixel(x, y).0[0] < 128)
            .count();
        assert!(ink > 1200, "only {ink} dark pixels");
    }
}

/// Not a normal test, because it takes a while without optimization:
///
///     cargo test --release --test engine -- --ignored --nocapture
#[test]
#[ignore]
fn long_documents_are_fast() {
    let dir = folder("long");
    let file = dir.join("long.pdf");
    let colors: Vec<[u8; 3]> = [RED, GREEN, BLUE].into_iter().cycle().take(2000).collect();
    report(&file, "long", &colors);
    let files = [file.clone(), file];
    for task in [
        Task::Merge,
        Task::TakeOut((0..2000).step_by(2).collect()),
        put_together((0..2000).map(|page| edit(page % 2, page, 0)).collect()),
        Task::Split(Split::EveryPage),
        Task::Compress(Level::Balanced),
        Task::PdfToImages(Format::Jpg, 72),
    ] {
        let start = std::time::Instant::now();
        let outcome = go(
            task.clone(),
            match task {
                Task::Merge | Task::Edit { .. } => &files,
                _ => &files[..1],
            },
            &dir,
        )
        .unwrap();
        let name = format!("{task:?}").chars().take(12).collect::<String>();
        eprintln!(
            "{name:12} {:6.2} s, {} files",
            start.elapsed().as_secs_f32(),
            outcome.files.len()
        );
    }
}

/// Runs the PDF tools on real files and compares what the pages look like. Set
/// QUICKCONVERT_SAMPLES to a folder with PDFs:
///
///     cargo test --release --test engine real_files -- --ignored --nocapture
#[test]
#[ignore]
fn real_files_look_the_same_afterwards() {
    let samples = std::env::var_os("QUICKCONVERT_SAMPLES").expect("QUICKCONVERT_SAMPLES is set");
    let dir = folder("real");
    let mut problems = Vec::new();
    for entry in std::fs::read_dir(samples).unwrap() {
        let file = entry.unwrap().path();
        let name = file.file_name().unwrap().to_str().unwrap().to_owned();
        // Passwords can be part of the name, as in "letter pw-1234.pdf".
        let password = name
            .split_once("pw-")
            .map_or("", |(_, end)| end.trim_end_matches(".pdf"));
        let original = Pages::open(&file, password).unwrap();
        let count = original.count();
        // Up to 12 pages from all over the file.
        let some: Vec<usize> = (0..count).step_by(count.div_ceil(12)).collect();
        let twice: Vec<(usize, usize)> = some
            .iter()
            .flat_map(|&p| [(p, p), (p, p + count)])
            .collect();
        let moved: Vec<(usize, usize)> = some.iter().copied().zip(0..).collect();
        let same: Vec<(usize, usize)> = some.iter().map(|&p| (p, p)).collect();
        // A mark in the upper left corner must not change anything else on the page.
        let mark = [line(&[(6.0, 6.0), (26.0, 6.0)], 6.0, BLUE, false)];
        let marked = some.iter().map(|&page| PageEdit {
            marks: mark.to_vec(),
            ..edit(0, page, 0)
        });
        let marked = put_together(marked.collect());
        for (task, files, pairs, limit) in [
            (Task::Merge, vec![file.clone(), file.clone()], twice, 0.01),
            (Task::TakeOut(some), vec![file.clone()], moved.clone(), 0.01),
            (marked.clone(), vec![file.clone()], moved, 0.01),
            (Task::Unlock, vec![file.clone()], same.clone(), 0.01),
            (
                Task::Compress(Level::Balanced),
                vec![file.clone()],
                same,
                6.0,
            ),
        ] {
            let outcome = go_with(task.clone(), &files, password, &dir).unwrap();
            let Some(new) = outcome.files.first() else {
                eprintln!("{name}: {:?}", outcome.notes);
                continue;
            };
            let pages = open(new);
            let mut worst: f64 = 0.0;
            for (before, after) in pairs {
                let mut a = original.draw(before, 1.0, &Cache::new()).unwrap();
                let b = pages.draw(after, 1.0, &Cache::new()).unwrap();
                if task == marked {
                    assert!(close(b.get_pixel(16, 6).0, BLUE), "{name}: page {before}");
                    for (x, y) in (0..32).flat_map(|x| (0..12).map(move |y| (x, y))) {
                        a.put_pixel(x, y, *b.get_pixel(x, y));
                    }
                }
                assert_eq!(a.dimensions(), b.dimensions());
                let sum: u64 = a
                    .as_raw()
                    .iter()
                    .zip(b.as_raw())
                    .map(|(a, b)| a.abs_diff(*b) as u64)
                    .sum();
                worst = worst.max(sum as f64 / a.as_raw().len() as f64);
            }
            let task = format!("{task:?}").chars().take(9).collect::<String>();
            eprintln!(
                "{name}: {task} {} -> {} bytes, differs by {worst:.3}",
                size(&file),
                size(new)
            );
            if worst > limit {
                problems.push(format!("{name} {task}: {worst:.3}"));
            }
        }
    }
    assert!(problems.is_empty(), "{problems:?}");
}
