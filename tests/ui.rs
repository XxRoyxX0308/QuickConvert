//! Drives the real window contents with simulated mouse and keyboard, off screen.
//! Set QUICKCONVERT_SHOTS to a folder to also save screenshots.

mod common;

use common::*;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Role, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lopdf::Document;
use quickconvert::app::QuickConvert;
use quickconvert::tool::Tool;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SIZE: Vec2 = vec2(1120.0, 720.0);

struct Window {
    harness: Harness<'static, Option<QuickConvert>>,
    dir: PathBuf,
}

impl Window {
    fn open(name: &str) -> Window {
        Window::open_sized(name, SIZE)
    }

    fn open_sized(name: &str, size: Vec2) -> Window {
        let mut harness = Harness::builder().with_size(size).wgpu().build_ui_state(
            |ui, app: &mut Option<QuickConvert>| match app {
                Some(app) => app.draw(ui),
                // Fonts take effect on the next frame, so draw nothing on the first one.
                None => *app = Some(QuickConvert::new(ui.ctx())),
            },
            None,
        );
        harness.run_steps(3);
        Window {
            harness,
            dir: folder(name),
        }
    }

    fn app(&mut self) -> &mut QuickConvert {
        self.harness.state_mut().as_mut().unwrap()
    }

    /// Makes PDFs with one page for each color.
    fn pdfs(&self, files: &[(&str, &[[u8; 3]])]) -> Vec<PathBuf> {
        let make = |(name, colors): &(&str, &[[u8; 3]])| {
            let path = self.dir.join(name);
            report(&path, name, colors);
            path
        };
        files.iter().map(make).collect()
    }

    fn drop_files(&mut self, files: &[PathBuf]) {
        self.app().add(files.to_vec());
        self.settle();
    }

    /// Lets work in the background finish.
    fn settle(&mut self) {
        let start = Instant::now();
        self.harness.run_steps(2);
        while !self.app().is_idle() {
            assert!(start.elapsed() < Duration::from_secs(30), "waited too long");
            std::thread::sleep(Duration::from_millis(10));
            self.harness.step();
        }
        self.harness.run_steps(2);
    }

    fn click(&mut self, name: &str) {
        self.harness.get_by_label_contains(name).click();
        self.harness.run_steps(2);
        self.settle();
    }

    /// Types a password and confirms it with Enter.
    fn password(&mut self, file: &str, password: &str) {
        let label = format!("Password of {file}");
        let field = self.harness.get_by_label(&label);
        field.focus();
        self.harness.run_steps(2);
        self.key(Modifiers::COMMAND, Key::A);
        self.harness.get_by_label(&label).type_text(password);
        self.harness.run_steps(2);
        self.key(Modifiers::NONE, Key::Enter);
        self.settle();
    }

    fn page(&self, number: usize) -> egui_kittest::Node<'_> {
        let pages = self.harness.get_all_by_role(Role::CheckBox);
        let name = Some(format!("Page {number}"));
        let mut found = pages.filter(|page| page.accesskit_node().label() == name);
        found.next().expect("the page is on screen")
    }

    fn shows(&self, text: &str) -> bool {
        self.harness
            .query_all_by_label_contains(text)
            .next()
            .is_some()
    }

    fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
        self.harness.run_steps(3);
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
        self.harness.event(Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        });
        self.harness.step();
    }

    /// Presses the mouse at one place and moves it to another. `button` lets go.
    fn hold(&mut self, from: Pos2, to: Pos2) {
        self.harness.event(Event::PointerMoved(from));
        self.harness.step();
        self.button(from, true);
        for i in 1..=8 {
            self.harness
                .event(Event::PointerMoved(from + (to - from) * (i as f32 / 8.0)));
            self.harness.step();
        }
    }

    fn list(&mut self) -> Vec<String> {
        let name = |p: &std::path::Path| p.file_name().unwrap().to_str().unwrap().to_owned();
        self.app().list().paths().map(name).collect()
    }

    fn results(&mut self) -> Vec<PathBuf> {
        self.app().outcome().expect("the job is done").files.clone()
    }

    fn shot(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("QUICKCONVERT_SHOTS") {
            let image = self.harness.render().unwrap();
            image
                .save(PathBuf::from(folder).join(format!("{name}.png")))
                .unwrap();
        }
    }
}

#[test]
fn merging_in_another_order() {
    let mut window = Window::open("merge");
    let files = window.pdfs(&[
        ("Invoice 10.pdf", &[RED]),
        ("Invoice 2.pdf", &[GREEN, BLUE]),
        (
            "\u{8acb}\u{6b3e}\u{55ae} \u{5341}\u{4e8c}\u{6708}.pdf",
            &[BLUE, RED, RED],
        ),
    ]);
    window.shot("first");
    window.click("Merge PDF");
    window.shot("merge empty");
    window.drop_files(&files[..1]);
    assert!(window.shows("Add at least one more file"));
    window.drop_files(&files[1..]);
    // Every batch is sorted, and added at the end.
    assert_eq!(
        window.list(),
        [
            "Invoice 10.pdf",
            "Invoice 2.pdf",
            "\u{8acb}\u{6b3e}\u{55ae} \u{5341}\u{4e8c}\u{6708}.pdf"
        ]
    );
    window.shot("merge");
    window.click("Move Invoice 2.pdf up");
    // Drags the last file to the top.
    let row =
        |window: &Window, text: &str| window.harness.get_by_label_contains(text).rect().center();
    let (from, to) = (row(&window, "3 pages"), row(&window, "2 pages"));
    window.hold(from, to - vec2(0.0, 45.0));
    window.shot("merge drag");
    window.button(to - vec2(0.0, 45.0), false);
    window.harness.run_steps(2);
    assert_eq!(
        window.list(),
        [
            "\u{8acb}\u{6b3e}\u{55ae} \u{5341}\u{4e8c}\u{6708}.pdf",
            "Invoice 2.pdf",
            "Invoice 10.pdf"
        ]
    );

    window.click("Merge 3 files");
    window.shot("merge done");
    let results = window.results();
    assert_eq!(
        results,
        [window
            .dir
            .join("\u{8acb}\u{6b3e}\u{55ae} \u{5341}\u{4e8c}\u{6708} merged.pdf")]
    );
    assert_eq!(Document::load(&results[0]).unwrap().page_iter().count(), 6);
    window.click("Do more files");
    assert!(window.shows("Drop your PDFs and images here"));
}

#[test]
fn keeping_pages_by_clicking_and_typing() {
    let mut window = Window::open("split");
    let colors: Vec<[u8; 3]> = [RED, GREEN, BLUE, WHITE]
        .into_iter()
        .cycle()
        .take(14)
        .collect();
    let files = window.pdfs(&[("Handbook.pdf", &colors)]);
    window.click("Edit pages");
    window.drop_files(&files);
    assert!(window.shows("Nothing is changed yet") && window.shows("Save 14 pages"));
    window.page(2).click();
    window.harness.run_steps(2);
    window.page(5).click_modifiers(Modifiers::SHIFT);
    window.harness.run_steps(2);
    assert!(window.shows("Save 4 pages"));
    window.shot("pages");

    // Typing changes the pages too. Mistakes are explained.
    let field = window.harness.get_by_role(Role::TextInput);
    field.focus();
    field.type_text(", 99");
    window.harness.run_steps(2);
    assert!(window.shows("There is no page 99") && window.shows("Check the page numbers"));
    window.key(Modifiers::NONE, Key::Backspace);
    assert!(window.shows("Save 5 pages"));
    window.click("Save 5 pages");
    assert_eq!(
        window.results(),
        [window.dir.join("Handbook pages 2-5, 9.pdf")]
    );
    window.click("Do more files");

    window.drop_files(&files);
    window.click("One PDF per page");
    window.click("Save 14 PDFs");
    window.shot("pages done");
    assert_eq!(window.results().len(), 14);
}

#[test]
fn moving_turning_and_removing_pages() {
    let mut window = Window::open("pages");
    let files = window.pdfs(&[("Scan.pdf", &[RED, GREEN, BLUE, WHITE, RED, GREEN])]);
    window.click("Edit pages");
    window.drop_files(&files);
    window.click("Turn page 2");
    window.click("Remove page 3");
    assert!(window.shows("Save 5 pages"));
    // Page 6 goes to the very front.
    let (from, to) = (
        window.page(6).rect().center(),
        window.page(1).rect().left_center(),
    );
    window.hold(from, to);
    window.shot("pages drag");
    window.button(to, false);
    window.harness.run_steps(2);
    let x = |window: &Window, page| window.page(page).rect().left();
    assert!(x(&window, 6) < x(&window, 1) && x(&window, 1) < x(&window, 2));
    // Dragging is not clicking: nothing is picked.
    assert!(window.shows("Save 5 pages"));
    window.shot("pages edited");
    window.click("Save 5 pages");
    let results = window.results();
    assert_eq!(results, [window.dir.join("Scan pages 6, 1-2, 4-5.pdf")]);
    let pages = quickconvert::render::Pages::open(&results[0], "").unwrap();
    let sizes: Vec<_> = (0..5).map(|page| pages.size(page)).collect();
    let (standing, lying) = ((300.0, 400.0), (400.0, 300.0));
    assert_eq!(sizes, [standing, standing, lying, standing, standing]);
    window.click("Do more files");

    // Everything can be taken back, and removed pages cannot be typed.
    window.drop_files(&files);
    window.click("Remove page 1");
    let field = window.harness.get_by_role(Role::TextInput);
    field.focus();
    field.type_text("1");
    window.harness.run_steps(2);
    assert!(window.shows("You removed page 1"));
    window.click("Undo all");
    window.click("Right");
    window.shot("pages turned");
    window.click("Save 6 pages");
    assert_eq!(window.results(), [window.dir.join("Scan edited.pdf")]);
}

#[test]
fn passwords_open_locked_files() {
    let mut window = Window::open("locked");
    let plain = window.pdfs(&[("plain.pdf", &[RED, GREEN, BLUE])]);
    let names = ["Bank 1.pdf", "Bank 2.pdf", "Salary.pdf"];
    let locked: Vec<PathBuf> = names.iter().map(|name| window.dir.join(name)).collect();
    for (file, password) in locked.iter().zip(["A123", "A123", "other"]) {
        lock(&plain[0], file, password, Lock::Aes256);
    }
    window.click("Unlock PDF");
    window.shot("unlock empty");
    window.drop_files(&locked);
    assert!(window.shows("Type the password of the locked file"));
    window.password("Bank 1.pdf", "wrong");
    assert!(window.shows("This password does not fit"));
    window.shot("unlock");
    // The second file has the same password, so it opens too.
    window.password("Bank 1.pdf", "A123");
    let left = window
        .harness
        .query_all_by_role(Role::PasswordInput)
        .count();
    assert_eq!(left, 1);
    window.password("Salary.pdf", "other");
    window.click("Unlock 3 PDFs");
    window.shot("unlock done");
    let results = window.results();
    assert_eq!(results.len(), 3);
    for file in &results {
        let pages = quickconvert::render::Pages::open(file, "").unwrap();
        assert_eq!(pages.count(), 3);
    }

    // Other tools ask too. Passwords are remembered as long as the window is open.
    window.app().open(Tool::EditPages);
    window.drop_files(&locked[1..2]);
    window.page(2).click();
    window.harness.run_steps(2);
    window.click("Save 1 page");
    assert!(window.shows("opens without a password"));
    let mut window = Window::open("locked again");
    window.app().open(Tool::EditPages);
    let file = window.pdfs(&[("p.pdf", &[RED, GREEN])]).remove(0);
    let locked = window.dir.join("locked.pdf");
    lock(&file, &locked, "A123", Lock::Rc4);
    window.drop_files(&[locked]);
    window.password("locked.pdf", "A123");
    assert!(window.shows("Save 2 pages"));
}

#[test]
fn merging_pdfs_with_images() {
    let mut window = Window::open("mixed");
    let mut files = window.pdfs(&[("Contract.pdf", &[WHITE, WHITE])]);
    files.push(window.dir.join("Signature.jpg"));
    turned_jpg(&files[1], &photo(800, 600), 6);
    window.drop_files(&files);
    assert!(window.shows("1 PDF and 1 image ready"));
    window.shot("first with both");
    window.click("Merge PDF");
    window.shot("merge both");
    window.click("Merge 2 files");
    let results = window.results();
    assert_eq!(Document::load(&results[0]).unwrap().page_iter().count(), 3);
}

#[test]
fn compressing_shows_what_was_saved() {
    let mut window = Window::open("compress");
    let (scan, small) = (window.dir.join("Scan.pdf"), window.dir.join("Letter.pdf"));
    page_with(
        &scan,
        "q 500 0 0 375 40 400 cm /P Do Q",
        vec![("P", jpg_stream(&photo(2000, 1500)))],
    );
    page_with(&small, "0 0 9 9 re f", vec![]);
    window.click("Compress PDF");
    window.drop_files(&[scan, small]);
    window.shot("compress");
    window.click("As small as possible");
    window.click("Compress 2 PDFs");
    window.shot("compress done");
    assert_eq!(window.results(), [window.dir.join("Scan compressed.pdf")]);
    assert!(window.shows("% smaller") && window.shows("Letter.pdf is already small"));
}

#[test]
fn pictures_to_pdf_and_back() {
    let mut window = Window::open("pictures");
    let (wide, phone, clear) = (
        window.dir.join("beach.png"),
        window.dir.join("IMG_0412.jpg"),
        window.dir.join("logo.webp"),
    );
    photo(900, 600).save(&wide).unwrap();
    turned_jpg(&phone, &photo(800, 600), 6);
    half_clear(300, 300).save(&clear).unwrap();
    window.click("Images to PDF");
    window.drop_files(&[wide, phone, clear]);
    assert!(window.shows("600 x 800 pixels"));
    window.click("White border");
    window.shot("images to pdf");
    window.click("Make a PDF");
    let pdf = window.results();
    window.click("All tools");
    window.click("PDF to images");
    window.drop_files(&pdf);
    window.click("PNG");
    window.shot("pdf to images");
    window.click("Save as images");
    window.shot("pdf to images done");
    assert_eq!(window.results().len(), 3);
}

#[test]
fn converting_leaves_out_other_files() {
    let mut window = Window::open("convert");
    let (a, b) = (window.dir.join("a.webp"), window.dir.join("b.jpg"));
    three_colors(300, 200).save(&a).unwrap();
    three_colors(300, 200).save(&b).unwrap();
    let notes = window.dir.join("notes.txt");
    std::fs::write(&notes, "hello").unwrap();
    window.click("Convert images");
    // A whole folder, a file twice, and one that does not fit.
    let dir = window.dir.clone();
    window.drop_files(&[dir, a, notes]);
    assert_eq!(window.list(), ["a.webp", "b.jpg"]);
    assert!(window.shows("notes.txt was left out"));
    let target = folder("convert target");
    window.app().save_in(target.clone());
    window.shot("convert");
    window.click("Convert 2 images");
    window.shot("convert done");
    assert_eq!(window.results(), [target.join("a.jpg")]);
    assert!(window.shows("b.jpg is already a JPG"));
}

#[test]
fn files_first_then_the_tool() {
    let mut window = Window::open("waiting");
    let files = window.pdfs(&[("a.pdf", &[RED]), ("b.pdf", &[GREEN])]);
    window.drop_files(&files);
    assert!(window.shows("2 PDFs ready"));
    window.shot("first with files");
    // Tools for pictures cannot be used with them.
    window.harness.get_by_label("Convert images").click();
    window.harness.run_steps(2);
    assert!(window.shows("2 PDFs ready"));
    window.click("Compress PDF");
    assert_eq!(window.list(), ["a.pdf", "b.pdf"]);
    // Going back keeps the files, for another tool.
    window.key(Modifiers::NONE, Key::Escape);
    window.click("Merge PDF");
    assert_eq!(window.list(), ["a.pdf", "b.pdf"]);
    window.click("Remove a.pdf");
    assert_eq!(window.list(), ["b.pdf"]);
}

#[test]
fn problems_are_explained() {
    let mut window = Window::open("problems");
    let files = window.pdfs(&[("good.pdf", &[RED]), ("also good.pdf", &[GREEN])]);
    let (locked, broken) = (window.dir.join("locked.pdf"), window.dir.join("broken.pdf"));
    lock(&files[0], &locked, "sesame", Lock::Aes128);
    std::fs::write(&broken, "nonsense").unwrap();
    window.click("Merge PDF");
    window.drop_files(&[files[0].clone(), files[1].clone(), locked, broken]);
    assert!(window.shows("Locked with a password") && window.shows("damaged"));
    assert!(window.shows("Remove the file marked in red first"));
    window.shot("problems");
    window.click("Merge 4 files");
    assert!(window.app().outcome().is_none());
    window.click("Remove locked.pdf");
    window.click("Remove broken.pdf");
    // The folder disappears before saving.
    let gone = window.dir.join("gone");
    window.app().save_in(gone);
    window.click("Merge 2 files");
    assert!(window.shows("Could not save"));
    window.shot("problems saving");
    assert!(window.app().outcome().is_none());

    window.app().open(Tool::EditPages);
    let broken = window.dir.join("broken.pdf");
    window.drop_files(&[broken]);
    assert!(window.shows("damaged"));
}

#[test]
fn everything_fits_into_the_smallest_window() {
    let mut window = Window::open_sized("smallest", vec2(940.0, 600.0));
    window.shot("small first");
    let long = "A very long name of a file that nobody would ever type but some programs make up anyway (final) (2).pdf";
    let files = window.pdfs(&[(long, &[RED, GREEN]), ("b.pdf", &[GREEN])]);
    window.app().open(Tool::PdfToImages);
    window.drop_files(&files);
    window.shot("small files");
    let button = window.harness.get_by_label("Save as images").rect();
    assert!(button.bottom() < 600.0, "{button:?}");
    window.app().open(Tool::EditPages);
    window.drop_files(&files[..1]);
    window.shot("small pages");
}
