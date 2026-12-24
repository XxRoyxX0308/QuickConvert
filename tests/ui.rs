//! Drives the real window contents with simulated mouse and keyboard, off screen.
//! Set QUICKCONVERT_SHOTS to a folder to also save screenshots.

mod common;

use common::*;
use eframe::egui::{
    Event, Key, Modifiers, PointerButton, Pos2, Rect, Role, TouchDeviceId, TouchId, TouchPhase,
    Vec2, ViewportEvent, ViewportId, pos2, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lopdf::Document;
use quickconvert::app::QuickConvert;
use quickconvert::marks::Mark;
use quickconvert::render::{Cache, Pages};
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
        self.app().drop_files(files.to_vec());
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
        // The whole name is best, but a part of it is enough.
        let exact = self.harness.query_all_by_label(name).next();
        match exact {
            Some(node) => node.click(),
            None => self.harness.get_by_label_contains(name).click(),
        }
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

    /// Clicks at a place, for example on the page.
    fn click_at(&mut self, place: Pos2) {
        self.harness.event(Event::PointerMoved(place));
        self.harness.step();
        self.button(place, true);
        self.button(place, false);
        self.harness.run_steps(2);
    }

    /// Draws a line on the page. 0, 0 is its upper left corner, and 1, 1 the lower right one.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        let (from, to) = (self.on_paper(from), self.on_paper(to));
        self.drag_between(from, to);
    }

    fn drag_between(&mut self, from: Pos2, to: Pos2) {
        self.hold(from, to);
        self.button(to, false);
        self.harness.run_steps(2);
    }

    fn paper(&self) -> Rect {
        self.harness.get_by_label("Page to draw on").rect()
    }

    fn on_paper(&self, (x, y): (f32, f32)) -> Pos2 {
        let paper = self.paper();
        paper.min + paper.size() * vec2(x, y)
    }

    fn type_text(&mut self, text: &str) {
        self.harness.event(Event::Text(text.to_owned()));
        self.harness.run_steps(2);
    }

    /// The marks on each page.
    fn marks(&mut self) -> Vec<Vec<Mark>> {
        let marks = |sheet: &quickconvert::sheets::Sheet| {
            sheet.marks.iter().map(|mark| (**mark).clone()).collect()
        };
        self.app().editor().sheets().iter().map(marks).collect()
    }

    /// Which page of its file every page is, counted from 1, and how far it is turned.
    fn order(&mut self) -> Vec<(usize, u16)> {
        let sheets = self.app().editor().sheets();
        sheets
            .iter()
            .map(|sheet| (sheet.page + 1, sheet.turn))
            .collect()
    }

    fn choose(&mut self, list: &str, entry: &str) {
        self.click(list);
        let role = |node: &egui_kittest::Node| node.accesskit_node().role() == Role::Button;
        // The list opens after everything else, so its entry is the last one with this name.
        let last = self.harness.get_all_by_label(entry).rfind(role);
        last.unwrap().click();
        self.harness.run_steps(2);
        self.settle();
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

fn many_colors(count: usize) -> Vec<[u8; 3]> {
    let colors = [RED, GREEN, BLUE, WHITE].into_iter().cycle();
    colors.take(count).collect()
}

#[test]
fn splitting_by_clicking_and_typing() {
    let mut window = Window::open("split");
    let files = window.pdfs(&[("Handbook.pdf", &many_colors(14))]);
    window.click("Split PDF");
    window.drop_files(&files);
    assert!(window.shows("Click the pages you want"));
    window.page(2).click();
    window.harness.run_steps(2);
    window.page(5).click_modifiers(Modifiers::SHIFT);
    window.harness.run_steps(2);
    window.shot("split");

    // Typing changes the pages too. Mistakes are explained.
    let field = window.harness.get_by_role(Role::TextInput);
    field.focus();
    field.type_text(", 99");
    window.harness.run_steps(2);
    assert!(window.shows("There is no page 99") && window.shows("Check the page numbers"));
    window.key(Modifiers::NONE, Key::Backspace);
    window.click("Save 5 pages");
    assert_eq!(
        window.results(),
        [window.dir.join("Handbook pages 2-5, 9.pdf")]
    );

    // The pages are still there afterwards.
    window.shot("split done");
    window.click("Back to the pages");
    assert!(window.shows("Save 5 pages"));
    window.click("Cut into parts");
    assert!(window.shows("Click where a new PDF starts"));
    window.page(4).click();
    window.page(9).click();
    window.harness.run_steps(2);
    window.shot("split parts");
    window.click("Save 3 PDFs");
    let counts = |files: Vec<PathBuf>| -> Vec<usize> {
        let count = |file: &PathBuf| Document::load(file).unwrap().page_iter().count();
        files.iter().map(count).collect()
    };
    assert_eq!(counts(window.results()), [3, 5, 6]);
    window.click("Back to the pages");
    window.click("Cut");
    window.click("Save 7 PDFs");
    assert_eq!(counts(window.results()), [2; 7]);
    window.click("Back to the pages");
    window.click("One PDF per page");
    window.click("Save 14 PDFs");
    assert_eq!(window.results().len(), 14);
}

#[test]
fn moving_turning_and_removing_pages() {
    let mut window = Window::open("pages");
    let files = window.pdfs(&[("Scan.pdf", &[RED, GREEN, BLUE, WHITE, RED, GREEN])]);
    window.click("Edit PDF");
    window.shot("edit empty");
    window.drop_files(&files);
    assert!(window.shows("Nothing is changed yet"));
    window.shot("edit");
    window.click("Turn page 2");
    window.click("Remove page 3");
    // The last page goes to the very front.
    let (from, to) = (
        window.page(5).rect().center(),
        window.page(1).rect().left_center(),
    );
    window.hold(from, to);
    window.shot("edit drag");
    window.button(to, false);
    window.harness.run_steps(2);
    let expected = [(6, 0), (1, 0), (2, 90), (4, 0), (5, 0)];
    assert_eq!(window.order(), expected);
    // Dragging is not clicking: nothing is picked.
    assert!(window.shows("All pages"));

    // Picked pages move together.
    window.page(2).click();
    window.harness.run_steps(2);
    window.page(4).click();
    window.harness.run_steps(2);
    assert!(window.shows("2 pages picked"));
    let (from, to) = (
        window.page(4).rect().center(),
        window.page(5).rect().right_center(),
    );
    window.hold(from, to);
    window.shot("edit drag two");
    window.button(to, false);
    window.harness.run_steps(2);
    let moved = [(6, 0), (2, 90), (5, 0), (1, 0), (4, 0)];
    assert_eq!(window.order(), moved);
    window.click("Turn left");
    let turned = [(6, 0), (2, 90), (5, 0), (1, 270), (4, 270)];
    assert_eq!(window.order(), turned);
    window.shot("edit picked");

    // Every step can be taken back, and done again.
    window.key(Modifiers::COMMAND, Key::Z);
    window.click("Undo");
    assert_eq!(window.order(), expected);
    window.click("Redo");
    assert_eq!(window.order(), moved);

    window.click("Save PDF");
    let results = window.results();
    assert_eq!(results, [window.dir.join("Scan edited.pdf")]);
    let pages = Pages::open(&results[0], "").unwrap();
    let sizes: Vec<_> = (0..5).map(|page| pages.size(page)).collect();
    let (standing, lying) = ((300.0, 400.0), (400.0, 300.0));
    assert_eq!(sizes, [standing, lying, standing, standing, standing]);

    window.click("Back to the pages");
    assert_eq!(window.order(), moved);
    window.click("Keep these");
    assert_eq!(window.order(), [(1, 0), (4, 0)]);
}

#[test]
fn picking_pages_with_a_box() {
    let mut window = Window::open("box");
    let files = window.pdfs(&[("Scan.pdf", &many_colors(40))]);
    window.click("Edit PDF");
    window.drop_files(&files);
    // Starts next to the first page, and ends on page 8, in the second row.
    let left_of = |window: &Window, n| window.page(n).rect().left_top() - vec2(3.0, 2.0);
    let (from, to) = (left_of(&window, 2), window.page(8).rect().center());
    window.hold(from, to);
    window.shot("box");
    assert!(window.shows("4 pages picked"));
    window.button(to, false);
    window.harness.run_steps(2);
    let field = |window: &Window| {
        let field = window.harness.get_by_role(Role::TextInput);
        field.accesskit_node().value().unwrap()
    };
    assert_eq!(field(&window), "2-3, 7-8");
    // Nothing was moved, and another box adds pages. This one starts below a page.
    assert!(window.shows("Nothing is changed yet"));
    let (from, to) = (
        window.page(10).rect().center_bottom() - vec2(25.0, 12.0),
        window.page(9).rect().center(),
    );
    window.hold(from, to);
    // What the box does not touch any longer is not picked any longer.
    assert_eq!(field(&window), "2-3, 7-10");
    window.harness.event(Event::PointerMoved(from));
    window.harness.run_steps(2);
    assert_eq!(field(&window), "2-3, 7-8");
    window.harness.event(Event::PointerMoved(to));
    window.harness.run_steps(2);
    // Escape takes back only this box.
    window.key(Modifiers::NONE, Key::Escape);
    assert_eq!(field(&window), "2-3, 7-8");
    window.button(to, false);
    window.harness.run_steps(2);
    assert_eq!(field(&window), "2-3, 7-8");

    // All of them can still be moved, also by the colored part around the paper.
    let (from, to) = (
        window.page(2).rect().center_bottom() - vec2(25.0, 12.0),
        window.page(1).rect().left_center(),
    );
    window.hold(from, to);
    window.button(to, false);
    window.harness.run_steps(2);
    let start: Vec<usize> = window.order()[..6].iter().map(|page| page.0).collect();
    assert_eq!(start, [2, 3, 7, 8, 1, 4]);
    // A click next to the pages picks nothing.
    let place = left_of(&window, 6);
    window.click_at(place);
    assert!(window.shows("All pages"));

    // At the lower end, the box goes on to pages that were out of sight.
    let from = left_of(&window, 6);
    window.hold(from, pos2(600.0, 700.0));
    window.harness.run_steps(200);
    window.shot("box scrolled");
    window.button(pos2(600.0, 700.0), false);
    window.harness.run_steps(2);
    let picked = field(&window);
    assert!(
        picked.starts_with("6-9, 11-14") && picked.ends_with("36-39"),
        "{picked}"
    );

    // The split tool takes out the pages in the box. There, it can also start on a page.
    window.app().open(Tool::Split);
    window.drop_files(&files);
    let (from, to) = (
        window.page(7).rect().center(),
        window.page(3).rect().center(),
    );
    window.hold(from, to);
    window.button(to, false);
    window.harness.run_steps(2);
    assert!(window.shows("Save 4 pages"));
    assert_eq!(field(&window), "2-3, 7-8");
}

#[test]
fn a_finger_scrolls_instead_of_drawing_a_box() {
    let mut window = Window::open("finger");
    let files = window.pdfs(&[("Scan.pdf", &many_colors(40))]);
    window.click("Split PDF");
    window.drop_files(&files);
    let (from, to) = (pos2(600.0, 600.0), pos2(600.0, 200.0));
    let touch = |window: &mut Window, phase, pos| {
        window.harness.event(Event::Touch {
            device_id: TouchDeviceId(0),
            id: TouchId(0),
            phase,
            pos,
            force: None,
        });
    };
    let before = window.page(6).rect().top();
    touch(&mut window, TouchPhase::Start, from);
    window.button(from, true);
    for i in 1..=10 {
        let at = from + (to - from) * (i as f32 / 10.0);
        touch(&mut window, TouchPhase::Move, at);
        window.harness.event(Event::PointerMoved(at));
        window.harness.step();
    }
    let moved = before - window.page(6).rect().top();
    assert!((300.0..=400.0).contains(&moved), "{moved}");
    touch(&mut window, TouchPhase::End, to);
    window.button(to, false);
    window.harness.run_steps(2);
    assert!(window.shows("Click the pages you want"));
    // The mouse still draws boxes afterwards.
    window.drag_between(pos2(500.0, 300.0), pos2(500.0, 400.0));
    assert!(!window.shows("Click the pages you want."));
}

#[test]
fn any_color_can_be_mixed() {
    let mut window = Window::open("colors");
    let files = window.pdfs(&[("Form.pdf", &[RED])]);
    window.click("Edit PDF");
    window.drop_files(&files);
    window.click("Draw and write");
    window.click("White");
    assert!(window.shows("does not remove it"));
    window.drag((0.1, 0.3), (0.9, 0.3));
    let color = |window: &mut Window| match window.marks()[0].last() {
        Some(Mark::Line(line)) => line.color,
        Some(Mark::Text(text)) => text.color,
        other => panic!("{other:?}"),
    };
    assert_eq!(color(&mut window), [255; 3]);

    let part = |window: &Window, name: &str, x: f32, y: f32| {
        let area = window.harness.get_by_label(name).rect();
        area.min + area.size() * vec2(x, y)
    };
    window.click("Custom color");
    // White has no hue, so the first one also gets strong.
    let place = part(&window, "Hue", 0.5, 0.5);
    window.click_at(place);
    let place = part(&window, "Shade", 0.999, 0.001);
    window.click_at(place);
    window.shot("draw mixer");
    // Drawing goes on right away, and closes the colors.
    window.drag((0.1, 0.5), (0.9, 0.5));
    assert!(window.harness.query_by_label("Hue").is_none());
    let [r, g, b] = color(&mut window);
    assert!(r < 5 && g > 250 && b > 250, "{r} {g} {b}");
    window.shot("draw mixed");

    // Codes work too. Something that is no color changes nothing.
    window.click("Black");
    window.click("Custom color");
    let field = window.harness.get_by_label("Color code");
    field.focus();
    window.harness.run_steps(2);
    window.key(Modifiers::COMMAND, Key::A);
    window.type_text("ff8000");
    window.type_text("99");
    window.key(Modifiers::NONE, Key::Escape);
    assert!(window.harness.query_by_label("Hue").is_none());
    assert!(window.shows("Page to draw on"));
    window.drag((0.1, 0.7), (0.9, 0.7));
    assert_eq!(color(&mut window), [255, 128, 0]);

    // Text that is being typed changes too, and so does what is selected.
    window.click("Text");
    let place = window.on_paper((0.3, 0.85));
    window.click_at(place);
    window.type_text("Teal");
    window.click("Custom color");
    let field = window.harness.get_by_label("Color code");
    field.focus();
    window.harness.run_steps(2);
    window.key(Modifiers::COMMAND, Key::A);
    window.type_text("#008080");
    window.shot("draw text mixer");
    assert_eq!(color(&mut window), [0, 128, 128]);
    let place = window.on_paper((0.9, 0.1));
    window.click_at(place);

    // The marker stays below white, in the window and in the PDF.
    window.click("Marker");
    assert!(window.harness.query_by_label("White").is_none());
    window.drag((0.5, 0.1), (0.5, 0.6));
    window.shot("draw colors");
    window.click("Save PDF");
    let pages = Pages::open(&window.results()[0], "").unwrap();
    let drawn = pages.draw(0, 1.0, &Cache::new()).unwrap();
    let at = |x: f32, y: f32| {
        let (width, height) = (drawn.width() as f32, drawn.height() as f32);
        drawn.get_pixel((x * width) as u32, (y * height) as u32).0
    };
    assert!(close(at(0.3, 0.3), WHITE) && close(at(0.5, 0.3), WHITE));
    assert!(close(at(0.3, 0.7), [255, 128, 0]), "{:?}", at(0.3, 0.7));
}

#[test]
fn putting_files_together_in_the_editor() {
    let mut window = Window::open("together");
    let mut files = window.pdfs(&[
        ("Contract.pdf", &[WHITE, WHITE]),
        ("Terms.pdf", &[GREEN, GREEN, GREEN]),
        ("plain.pdf", &[BLUE]),
    ]);
    let locked = window.dir.join("Bank.pdf");
    lock(&files.pop().unwrap(), &locked, "A123", Lock::Aes256);
    let photo_file = window.dir.join("Receipt.jpg");
    turned_jpg(&photo_file, &photo(800, 600), 6);
    window.click("Edit PDF");
    window.drop_files(&[files[1].clone(), photo_file, locked, files[0].clone()]);
    let names = |window: &mut Window| -> Vec<String> {
        let sheets = window.app().editor().sheets().iter();
        sheets.map(|sheet| sheet.name.to_string()).collect()
    };
    // Sorted by name. The locked file waits for its password, and finds its place afterwards.
    assert_eq!(
        names(&mut window),
        [
            "Contract.pdf",
            "Contract.pdf",
            "Receipt.jpg",
            "Terms.pdf",
            "Terms.pdf",
            "Terms.pdf"
        ]
    );
    assert!(window.shows("Type the password of the locked file"));
    window.shot("edit locked");
    window.password("Bank.pdf", "A123");
    assert_eq!(names(&mut window)[..2], ["Bank.pdf", "Contract.pdf"]);
    // Images get pages like those of the PDFs.
    let size = window.app().editor().sheets()[3].size();
    assert_eq!((size.x, size.y), (300.0, 400.0));

    window.choose("Split", "Cut into parts");
    assert!(window.shows("Say where a new PDF starts"));
    let field = window.harness.get_by_label("New PDFs start at page");
    field.focus();
    window.harness.run_steps(2);
    window.type_text("4, 5");
    window.choose("Compress", "Smaller");
    window.shot("edit parts");
    window.click("Save 3 PDFs");
    window.shot("edit parts done");
    let results = window.results();
    let part = |n| {
        let folder = window.dir.join("Bank parts");
        folder.join(format!("Bank part {n}.pdf"))
    };
    assert_eq!(results, [part(1), part(2), part(3)]);
    assert_eq!(Document::load(&results[2]).unwrap().page_iter().count(), 3);
    assert!(window.shows("opens without a password"));
}

#[test]
fn drawing_and_writing_on_a_page() {
    let mut window = Window::open("draw");
    let files = window.pdfs(&[("Form.pdf", &[WHITE, WHITE, WHITE])]);
    window.click("Edit PDF");
    window.drop_files(&files);
    // The second page is turned before drawing on it.
    window.click("Turn page 2");
    window.click("Draw and write");
    window.shot("draw empty");
    window.click("Show page 2");
    let paper = window.paper();
    assert!((paper.width() / paper.height() - 4.0 / 3.0).abs() < 0.01);

    window.click("Red");
    window.drag((0.1, 0.5), (0.4, 0.5));
    window.click("Marker");
    // Text stays readable while the marker goes over it.
    let (from, to) = (window.on_paper((0.94, 0.2)), window.on_paper((0.94, 0.5)));
    window.hold(from, to);
    window.shot("draw marker");
    window.button(to, false);
    window.harness.run_steps(2);
    window.key(Modifiers::COMMAND, Key::Z);
    window.drag((0.1, 0.7), (0.6, 0.7));
    window.click("Text");
    let place = window.on_paper((0.5, 0.3));
    window.click_at(place);
    window.type_text("Approved \u{6838}\u{51c6}");
    window.shot("draw typing");
    // A click somewhere else ends the text, and does not start a new one.
    let place = window.on_paper((0.8, 0.9));
    window.click_at(place);
    let marks = window.marks();
    assert_eq!([marks[0].len(), marks[1].len(), marks[2].len()], [0, 3, 0]);
    let [Mark::Line(pen), Mark::Line(marker), Mark::Text(text)] = marks[1].as_slice() else {
        panic!("{marks:?}");
    };
    assert!(!pen.marker && marker.marker && pen.color[0] > 150);
    assert_eq!(
        (text.text.as_str(), text.turn),
        ("Approved \u{6838}\u{51c6}", 270)
    );
    // It is still selected, and can be made bigger and moved.
    window.shot("draw");
    let start = text.corner;
    window.click("Select");
    window.drag((0.55, 0.3), (0.3, 0.15));
    let Mark::Text(moved) = &window.marks()[1][2] else {
        panic!("still text");
    };
    // On the turned page, going left is going down, and going up is going left.
    let by = moved.corner - start;
    assert!((by - vec2(-45.0, 100.0)).length() < 3.0, "{by:?}");
    window.key(Modifiers::NONE, Key::ArrowRight);
    window.key(Modifiers::NONE, Key::ArrowRight);
    window.key(Modifiers::COMMAND, Key::Z);
    let Mark::Text(back) = &window.marks()[1][2] else {
        panic!("still text");
    };
    assert_eq!(back.corner, moved.corner);

    // The picture is dropped on the page.
    let logo = window.dir.join("logo.png");
    half_clear(300, 200).save(&logo).unwrap();
    window.drop_files(&[logo]);
    let marks = window.marks();
    let Some(Mark::Image(image)) = marks[1].last() else {
        panic!("{marks:?}");
    };
    assert_eq!(image.turn, 270);
    window.shot("draw image");
    window.click("Copy to all pages");
    let marks = window.marks();
    assert_eq!([marks[0].len(), marks[1].len(), marks[2].len()], [1, 4, 1]);
    assert!(matches!(&marks[0][0], Mark::Image(image) if image.turn == 0));

    // The eraser only takes lines.
    window.click("Eraser");
    window.drag((0.05, 0.45), (0.95, 0.95));
    let left = window.marks()[1].len();
    assert_eq!(left, 2, "{:?}", window.marks()[1]);
    window.click("Undo");
    window.shot("draw all");

    // What was made looks the same as in the window.
    window.click("Pages");
    window.shot("edit with marks");
    window.click("Save PDF");
    let pages = Pages::open(&window.results()[0], "").unwrap();
    assert_eq!(pages.size(1), (400.0, 300.0));
    let drawn = pages.draw(1, 2.0, &Cache::new()).unwrap();
    drawn.save(window.dir.join("page 2.png")).unwrap();
    let at = |x: f32, y: f32| {
        let (width, height) = (drawn.width() as f32, drawn.height() as f32);
        drawn.get_pixel((x * width) as u32, (y * height) as u32).0
    };
    assert!(close(at(0.2, 0.5), [205, 32, 32]), "{:?}", at(0.2, 0.5));
    assert!(close(at(0.5, 0.7), [255, 235, 90]), "{:?}", at(0.5, 0.7));
    assert!(close(at(0.4, 0.4), RED) && close(at(0.6, 0.6), WHITE));
}

#[test]
fn text_can_be_changed_later() {
    let mut window = Window::open("retype");
    // Only tests stop when a letter has no font. The real window draws a box instead.
    let policy = eframe::egui::MissingGlyphPolicy::Tofu;
    window.harness.ctx.set_missing_glyph_policy(policy);
    let files = window.pdfs(&[("Form.pdf", &[WHITE])]);
    window.click("Edit PDF");
    window.drop_files(&files);
    window.click("Draw and write");
    window.click("Text");
    let place = window.on_paper((0.2, 0.5));
    window.click_at(place);
    window.type_text("Tom");
    // Saving takes text along that is still being typed.
    window.click("Save PDF");
    assert!(window.marks()[0].len() == 1);
    window.click("Back to the pages");
    assert!(window.shows("Page to draw on"));
    window.click_at(place + vec2(4.0, 0.0));
    window.key(Modifiers::COMMAND, Key::A);
    window.type_text("Anna \u{f0000}");
    window.key(Modifiers::NONE, Key::Escape);
    assert!(window.shows("cannot be written"));
    let texts = |window: &mut Window| -> Vec<String> {
        let text = |mark: &Mark| match mark {
            Mark::Text(text) => text.text.clone(),
            other => panic!("{other:?}"),
        };
        window.marks()[0].iter().map(text).collect()
    };
    assert_eq!(texts(&mut window), ["Anna"]);
    window.click("Undo");
    assert_eq!(texts(&mut window), ["Tom"]);
    // Text without letters is no text.
    window.click_at(place + vec2(4.0, 0.0));
    window.key(Modifiers::COMMAND, Key::A);
    window.key(Modifiers::NONE, Key::Backspace);
    window.key(Modifiers::NONE, Key::Escape);
    assert!(texts(&mut window).is_empty());

    // Zooming shows a part of the page.
    let before = window.paper();
    window.click("Zoom in");
    window.click("Zoom in");
    let after = window.paper();
    assert!(after.width() > before.width() * 1.5);
    let moved = after.center() - before.center();
    assert!(moved.length() < 3.0, "{moved:?}, {before:?} to {after:?}");
    window.shot("draw zoomed");
    // The wheel zooms in on what is below the mouse.
    let corner = after.min + vec2(200.0, 200.0);
    let on_page = |paper: Rect| (corner - paper.min) / paper.size();
    window.harness.event(Event::PointerMoved(corner));
    window.harness.step();
    window.harness.event(Event::Zoom(1.3));
    window.harness.run_steps(6);
    let closer = window.paper();
    assert!(closer.width() > after.width() * 1.2);
    let slip = on_page(closer) - on_page(after);
    assert!(slip.length() < 0.01, "{slip:?}");
}

#[test]
fn changes_are_not_lost_by_accident() {
    let mut window = Window::open("leaving");
    let files = window.pdfs(&[("Scan.pdf", &[RED, GREEN, BLUE])]);
    window.click("Edit PDF");
    window.drop_files(&files);
    window.click("Remove page 1");
    // With an open list, Escape only closes that.
    window.click("Compress");
    assert!(window.shows("As small as possible"));
    window.key(Modifiers::NONE, Key::Escape);
    assert!(!window.shows("As small as possible"));
    assert!(!window.shows("Your changes are not saved"));
    window.key(Modifiers::NONE, Key::Escape);
    assert!(window.shows("Your changes are not saved"));
    window.shot("leaving");
    window.click("Keep editing");
    assert_eq!(window.order().len(), 2);
    // Closing the window asks too, and Escape means no.
    let viewports = &mut window.harness.input_mut().viewports;
    let events = &mut viewports.entry(ViewportId::ROOT).or_default().events;
    events.push(ViewportEvent::Close);
    window.harness.run_steps(2);
    assert!(window.shows("Your changes are not saved"));
    window.key(Modifiers::NONE, Key::Escape);
    assert!(!window.shows("Your changes are not saved"));
    assert_eq!(window.order().len(), 2);
    window.click("All tools");
    window.click("Leave without saving");
    assert!(window.shows("1 PDF ready"));
    // Without changes, there is nothing to ask.
    window.click("Edit PDF");
    assert_eq!(window.order().len(), 3);
    window.key(Modifiers::NONE, Key::Escape);
    assert!(window.shows("1 PDF ready"));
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
    window.app().open(Tool::Split);
    window.drop_files(&locked[1..2]);
    window.page(2).click();
    window.harness.run_steps(2);
    window.click("Save 1 page");
    assert!(window.shows("opens without a password"));
    let mut window = Window::open("locked again");
    window.app().open(Tool::Edit);
    let file = window.pdfs(&[("p.pdf", &[RED, GREEN])]).remove(0);
    let locked = window.dir.join("locked.pdf");
    lock(&file, &locked, "A123", Lock::Rc4);
    window.drop_files(&[locked]);
    window.password("locked.pdf", "A123");
    // Even without changes there is something to save: a copy that opens without a password.
    window.click("Save PDF");
    assert!(window.shows("opens without a password"));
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

    for tool in [Tool::Edit, Tool::Split] {
        window.app().open(tool);
        let broken = window.dir.join("broken.pdf");
        window.drop_files(&[broken]);
        assert!(window.shows("damaged"));
        window.click("Remove broken.pdf");
        assert!(!window.shows("damaged"));
    }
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
    window.app().open(Tool::Split);
    window.drop_files(&files[..1]);
    window.shot("small split");
    window.app().open(Tool::Edit);
    window.drop_files(&files[..1]);
    window.choose("Split", "Cut into parts");
    window.shot("small edit");
    window.click("Draw and write");
    window.click("Text");
    window.shot("small draw");
    let button = window.harness.get_by_label("Save PDF").rect();
    assert!(button.bottom() < 600.0, "{button:?}");
}
