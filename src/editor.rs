//! The main tool: puts pages of several files together, changes them, and says how to save them.

use crate::canvas::{Act, Canvas};
use crate::compress::Level;
use crate::files::List;
use crate::grid::{Change, Grid, Shown};
use crate::job::{Split, Task, list_pages, parse_pages};
use crate::pdf::PageEdit;
use crate::sheets::{Previews, Sheet, View};
use crate::theme;
use crate::tool::Kind;
use eframe::egui::{self, Key, Modifiers, Pos2};
use egui_phosphor::regular as icon;
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// How many changes can be taken back.
const MOST_UNDO: usize = 100;

#[derive(Clone, Copy, PartialEq)]
pub enum Desk {
    /// All pages next to each other.
    Pages,
    /// One page, to draw and write on it.
    Draw,
}

#[derive(Clone, Copy, PartialEq)]
enum Cut {
    No,
    EveryPage,
    Parts,
}

impl Cut {
    fn name(self) -> &'static str {
        match self {
            Cut::No => "One PDF",
            Cut::EveryPage => "One PDF per page",
            Cut::Parts => "Cut into parts",
        }
    }
}

fn level_name(level: Option<Level>) -> &'static str {
    match level {
        None => "Keep the quality",
        Some(Level::Light) => "A bit smaller",
        Some(Level::Balanced) => "Smaller",
        Some(Level::Strong) => "As small as possible",
    }
}

pub struct Editor {
    pub desk: Desk,
    /// The pages of the new PDF.
    sheets: Vec<Sheet>,
    next_id: u64,
    /// Files whose pages were added already.
    known: HashSet<u64>,
    past: Vec<Vec<Sheet>>,
    future: Vec<Vec<Sheet>>,
    /// The name of the last change. Changes with the same name are undone together.
    last: String,
    /// Whether something was changed that is not saved yet.
    pub is_unsaved: bool,
    picked: BTreeSet<u64>,
    /// Where a selection with Shift starts.
    anchor: u64,
    /// The picked pages as text.
    text: String,
    error: Option<String>,
    cut: Cut,
    /// Where new PDFs start, as text and as places counted from 0.
    starts: String,
    cuts: Vec<usize>,
    cut_error: Option<String>,
    level: Option<Level>,
    grid: Grid,
    pub canvas: Canvas,
    previews: Previews,
}

impl Default for Editor {
    fn default() -> Self {
        Editor {
            desk: Desk::Pages,
            sheets: Vec::new(),
            next_id: 0,
            known: HashSet::new(),
            past: Vec::new(),
            future: Vec::new(),
            last: String::new(),
            is_unsaved: false,
            picked: BTreeSet::new(),
            anchor: 0,
            text: String::new(),
            error: None,
            cut: Cut::No,
            starts: String::new(),
            cuts: Vec::new(),
            cut_error: None,
            level: None,
            grid: Grid::default(),
            canvas: Canvas::default(),
            previews: Previews::default(),
        }
    }
}

impl Editor {
    pub fn update(&mut self, ctx: &egui::Context, list: &List) {
        self.previews.update(ctx);
        if let Some(act) = self.canvas.update(ctx, &self.sheets) {
            self.apply(act);
        }
        for (place, item) in list.items.iter().enumerate() {
            if item.pages.is_none() || !self.known.insert(item.id) {
                continue;
            }
            let new = Sheet::all_of(item, &mut self.next_id);
            // Files can be ready in any order. Their pages go after those of the files before.
            let before: HashSet<u64> = list.items[..place].iter().map(|item| item.id).collect();
            let is_before = |sheet: &Sheet| before.contains(&sheet.file);
            let at = self.sheets.iter().rposition(is_before).map_or(0, |i| i + 1);
            let add = |sheets: &mut Vec<Sheet>| drop(sheets.splice(at..at, new));
            if self.past.is_empty() {
                add(&mut self.sheets);
                self.tidy();
            } else {
                self.change("add", add);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.sheets.is_empty()
    }

    pub fn is_busy(&self) -> bool {
        self.previews.is_busy() || self.canvas.is_busy()
    }

    pub fn sheets(&self) -> &[Sheet] {
        &self.sheets
    }

    /// Changes the pages in a way that can be undone. Without a name, it is undone on its own.
    fn change(&mut self, name: &str, work: impl FnOnce(&mut Vec<Sheet>)) {
        if name.is_empty() || name != self.last {
            self.past.push(self.sheets.clone());
            if self.past.len() > MOST_UNDO {
                self.past.remove(0);
            }
        }
        self.last = name.to_owned();
        self.future.clear();
        self.is_unsaved = true;
        work(&mut self.sheets);
        self.tidy();
    }

    /// Makes everything fit that depends on which pages there are.
    fn tidy(&mut self) {
        let ids: HashSet<u64> = self.sheets.iter().map(|sheet| sheet.id).collect();
        self.picked.retain(|id| ids.contains(id));
        self.write_field();
        self.read_starts();
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo(&mut self) {
        self.finish_typing();
        if let Some(sheets) = self.past.pop() {
            self.future
                .push(std::mem::replace(&mut self.sheets, sheets));
            self.after_undo();
        }
    }

    pub fn redo(&mut self) {
        self.finish_typing();
        if let Some(sheets) = self.future.pop() {
            self.past.push(std::mem::replace(&mut self.sheets, sheets));
            self.after_undo();
        }
    }

    fn after_undo(&mut self) {
        self.last.clear();
        self.is_unsaved = self.can_undo();
        self.canvas.deselect();
        self.tidy();
    }

    fn apply(&mut self, act: Act) {
        match act {
            Act::Marks(id, marks, name) => self.change(&name, |sheets| {
                if let Some(sheet) = sheets.iter_mut().find(|sheet| sheet.id == id) {
                    sheet.marks = marks;
                }
            }),
            Act::Everywhere(id, mark) => self.change("", |sheets| {
                let Some(from) = sheets.iter().find(|sheet| sheet.id == id).cloned() else {
                    return;
                };
                let seen = View::new(&from, Pos2::ZERO, 1.0);
                for sheet in sheets.iter_mut().filter(|sheet| sheet.id != id) {
                    // Measured from the upper left corner, as the pages are seen.
                    let new = View::new(sheet, Pos2::ZERO, 1.0);
                    let shift = new.rect.min - seen.rect.min;
                    let place = |at| new.to_page(seen.to_screen(at) + shift);
                    let turn = (from.turn + 360 - sheet.turn) % 360;
                    sheet.marks.push(Arc::new(mark.moved(place, turn)));
                }
            }),
        }
    }

    /// Takes over text that is still being typed.
    pub fn finish_typing(&mut self) {
        if let Some(act) = self.canvas.finish_typing(&self.sheets) {
            self.apply(act);
        }
    }

    /// Whether files that are dropped now go on the page, instead of becoming new pages.
    pub fn takes_photos<'a>(&self, paths: impl IntoIterator<Item = &'a PathBuf>) -> bool {
        let is_photo = |path: &PathBuf| Kind::of(path) == Some(Kind::Image);
        self.desk == Desk::Draw && !self.is_empty() && paths.into_iter().all(is_photo)
    }

    fn places(&self, sheets: &BTreeSet<u64>) -> Vec<usize> {
        let is_there = |&place: &usize| sheets.contains(&self.sheets[place].id);
        (0..self.sheets.len()).filter(is_there).collect()
    }

    fn pick(&mut self, pages: BTreeSet<u64>) {
        self.picked = pages;
        self.write_field();
    }

    fn write_field(&mut self) {
        self.text = list_pages(&self.places(&self.picked));
        self.error = None;
    }

    fn read_field(&mut self) {
        match parse_pages(&self.text, self.sheets.len()) {
            Ok(places) => {
                self.picked = places.iter().map(|&place| self.sheets[place].id).collect();
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn read_starts(&mut self) {
        match parse_pages(&self.starts, self.sheets.len()) {
            Ok(places) => {
                self.cuts = places.into_iter().filter(|&place| place > 0).collect();
                self.cut_error = None;
            }
            Err(error) => self.cut_error = Some(error),
        }
    }

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        if self.sheets.is_empty() {
            return;
        }
        let is_free = !ui.ctx().text_edit_focused() && !self.grid.is_dragging();
        if ui.is_enabled() && is_free {
            self.keys(ui);
        }
        if self.desk == Desk::Draw {
            if let Some(act) = self.canvas.draw(ui, &self.sheets, &mut self.previews) {
                self.apply(act);
            }
            return;
        }
        let shown = Shown {
            sheets: &self.sheets,
            picked: &self.picked,
            cuts: match self.cut {
                Cut::Parts => &self.cuts,
                _ => &[],
            },
            editing: true,
            boxes: true,
        };
        match self.grid.draw(ui, &mut self.previews, &shown) {
            Some(Change::Click(place)) => self.click(place, ui.input(|i| i.modifiers.shift)),
            Some(Change::Open(place)) => {
                self.canvas.show(self.sheets[place].id);
                self.desk = Desk::Draw;
            }
            Some(Change::Turn(place)) => self.turn(BTreeSet::from([self.sheets[place].id]), 90),
            Some(Change::Remove(place)) => self.change("", |sheets| drop(sheets.remove(place))),
            Some(Change::Move(from, gap)) => self.move_to(from, gap),
            Some(Change::Pick(pages)) => self.pick(pages),
            None => {}
        }
    }

    fn keys(&mut self, ui: &egui::Ui) {
        let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || pressed(Modifiers::COMMAND, Key::Y)
        {
            self.redo();
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            self.undo();
        }
        if self.desk == Desk::Pages {
            if pressed(Modifiers::COMMAND, Key::A) {
                self.pick(self.sheets.iter().map(|sheet| sheet.id).collect());
            } else if !self.picked.is_empty() && pressed(Modifiers::NONE, Key::Escape) {
                self.pick(BTreeSet::new());
            } else if pressed(Modifiers::NONE, Key::Delete) && self.can_remove() {
                self.remove_picked();
            }
        }
    }

    fn click(&mut self, place: usize, shift: bool) {
        let id = self.sheets[place].id;
        let mut picked = self.picked.clone();
        let start = self.sheets.iter().position(|sheet| sheet.id == self.anchor);
        if shift && let Some(start) = start {
            let range = &self.sheets[start.min(place)..=start.max(place)];
            picked.extend(range.iter().map(|sheet| sheet.id));
        } else if !picked.remove(&id) {
            picked.insert(id);
        }
        self.anchor = id;
        self.pick(picked);
    }

    fn turn(&mut self, pages: BTreeSet<u64>, by: u16) {
        self.change("", |sheets| {
            let chosen = sheets.iter_mut().filter(|sheet| pages.contains(&sheet.id));
            chosen.for_each(|sheet| sheet.turn = (sheet.turn + by) % 360);
        });
    }

    fn can_remove(&self) -> bool {
        !self.picked.is_empty() && self.picked.len() < self.sheets.len()
    }

    fn remove_picked(&mut self) {
        let picked = std::mem::take(&mut self.picked);
        self.change("", |sheets| {
            sheets.retain(|sheet| !picked.contains(&sheet.id))
        });
    }

    /// Moves a page to a gap between two others. If it is picked, all picked pages come along.
    fn move_to(&mut self, from: usize, gap: usize) {
        let id = self.sheets[from].id;
        let moving = if self.picked.contains(&id) {
            self.picked.clone()
        } else {
            BTreeSet::from([id])
        };
        let is_moving = |sheet: &Sheet| moving.contains(&sheet.id);
        let before = self.sheets[..gap].iter().filter(|sheet| !is_moving(sheet));
        let at = before.count();
        let (moved, mut order): (Vec<Sheet>, Vec<Sheet>) =
            self.sheets.iter().cloned().partition(is_moving);
        order.splice(at..at, moved);
        let same = order.iter().map(|sheet| sheet.id);
        if !same.eq(self.sheets.iter().map(|sheet| sheet.id)) {
            self.change("", |sheets| *sheets = order);
        }
    }

    /// The settings next to the pages.
    pub fn draw_options(&mut self, ui: &mut egui::Ui) {
        if self.sheets.is_empty() {
            return;
        }
        if self.desk == Desk::Draw {
            if let Some(act) = self.canvas.draw_options(ui, &self.sheets) {
                self.apply(act);
            }
            return;
        }
        let all = self.picked.is_empty();
        let title = match self.picked.len() {
            0 => "All pages".to_owned(),
            1 => "1 page picked".to_owned(),
            n => format!("{n} pages picked"),
        };
        let label = ui.label(theme::strong(title));
        let field = theme::text_field(&mut self.text, "Pick pages, such as 1-3, 5");
        if ui.add(field).labelled_by(label.id).changed() {
            self.read_field();
        }
        if let Some(error) = &self.error {
            ui.label(egui::RichText::new(error).color(theme::ALERT).size(13.5));
        }
        let half = (ui.available_width() - 8.0) / 2.0;
        let wide = |ui: &mut egui::Ui, symbol: &str, name: &str, enabled: bool| {
            let button = egui::Button::new(format!("{symbol}  {name}"));
            ui.add_enabled(enabled, button.min_size(egui::vec2(half, 36.0)))
        };
        ui.horizontal(|ui| {
            for (symbol, name, by) in [
                (icon::ARROW_COUNTER_CLOCKWISE, "Turn left", 270),
                (icon::ARROW_CLOCKWISE, "Turn right", 90),
            ] {
                if wide(ui, symbol, name, true).clicked() {
                    let pages = self.sheets.iter().map(|sheet| sheet.id);
                    let pages = pages.filter(|id| all || self.picked.contains(id));
                    self.turn(pages.collect(), by);
                }
            }
        });
        ui.horizontal(|ui| {
            if wide(ui, icon::TRASH, "Remove", self.can_remove()).clicked() {
                self.remove_picked();
            }
            let keep = wide(ui, icon::CHECK, "Keep these", self.can_remove());
            if keep.on_hover_text("Remove all other pages").clicked() {
                let picked = std::mem::take(&mut self.picked);
                self.change("", |sheets| {
                    sheets.retain(|sheet| picked.contains(&sheet.id))
                });
            }
        });
        ui.add_space(4.0);
        ui.label(theme::soft(
            "Click pages to pick them, or drag a box from an empty spot. Drag a page to move it. Double-click it to draw.",
        ));
    }

    /// What to do with the pages when they are saved.
    pub fn draw_finish(&mut self, ui: &mut egui::Ui) {
        let row =
            |ui: &mut egui::Ui, name: &str, chosen: &str, list: &mut dyn FnMut(&mut egui::Ui)| {
                ui.horizontal(|ui| {
                    let size = egui::vec2(74.0, 34.0);
                    let left = egui::Layout::left_to_right(egui::Align::Center);
                    let label = ui.allocate_ui_with_layout(size, left, |ui| {
                        ui.set_min_width(size.x);
                        ui.label(theme::strong(name))
                    });
                    let label = label.inner;
                    let response = egui::ComboBox::from_id_salt(name)
                        .width(ui.available_width())
                        .selected_text(chosen)
                        .show_ui(ui, list);
                    response.response.labelled_by(label.id);
                });
            };
        row(ui, "Split", self.cut.name(), &mut |ui| {
            for cut in [Cut::No, Cut::EveryPage, Cut::Parts] {
                ui.selectable_value(&mut self.cut, cut, cut.name());
            }
        });
        if self.cut == Cut::Parts {
            let field = theme::text_field(&mut self.starts, "New PDFs start at page, such as 4, 9");
            let response = ui.add(field);
            response.widget_info(|| {
                let mut info = egui::WidgetInfo::new(egui::Role::TextInput);
                info.label = Some("New PDFs start at page".to_owned());
                info
            });
            if response.changed() {
                self.read_starts();
            }
            if let Some(error) = &self.cut_error {
                ui.label(egui::RichText::new(error).color(theme::ALERT).size(13.5));
            }
        }
        row(ui, "Compress", level_name(self.level), &mut |ui| {
            for level in [
                None,
                Some(Level::Light),
                Some(Level::Balanced),
                Some(Level::Strong),
            ] {
                ui.selectable_value(&mut self.level, level, level_name(level));
            }
        });
    }

    /// Whether saving would only make a copy of the file.
    fn is_plain_copy(&self, list: &List) -> bool {
        let [item] = list.items.as_slice() else {
            return false;
        };
        let same = |(place, sheet): (usize, &Sheet)| sheet.page == place && sheet.is_untouched();
        let is_whole = item
            .pages
            .as_ref()
            .is_some_and(|pages| pages.count() == self.sheets.len());
        let opens = !item.has_password() && Kind::of(&item.path) == Some(Kind::Pdf);
        let is_kept = self.cut == Cut::No && self.level.is_none();
        opens && is_whole && is_kept && self.sheets.iter().enumerate().all(same)
    }

    /// What to do, or what is still missing.
    pub fn task(&self, list: &List) -> Result<Task, &'static str> {
        let split = match self.cut {
            Cut::No => None,
            Cut::EveryPage => Some(Split::EveryPage),
            Cut::Parts if self.cut_error.is_some() => return Err("Check the page numbers."),
            Cut::Parts if self.cuts.is_empty() => return Err("Say where a new PDF starts."),
            Cut::Parts => Some(Split::At(self.cuts.clone())),
        };
        if self.is_plain_copy(list) && !self.canvas.is_typing() {
            return Err("Nothing is changed yet.");
        }
        let file = |sheet: &Sheet| list.items.iter().position(|item| item.id == sheet.file);
        let edit = |sheet: &Sheet| {
            Some(PageEdit {
                file: file(sheet)?,
                page: sheet.page,
                turn: sheet.turn,
                marks: sheet.marks.clone(),
            })
        };
        Ok(Task::Edit {
            pages: self.sheets.iter().filter_map(edit).collect(),
            split,
            level: self.level,
        })
    }

    pub fn button(&self) -> String {
        let count = match self.cut {
            Cut::No => 1,
            Cut::EveryPage => self.sheets.len(),
            Cut::Parts => self.cuts.len() + 1,
        };
        match count {
            0 | 1 => "Save PDF".to_owned(),
            _ => format!("Save {count} PDFs"),
        }
    }
}
