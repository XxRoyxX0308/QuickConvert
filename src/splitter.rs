//! Cutting a PDF up, and taking pages out of it.

use crate::files::List;
use crate::grid::{Change, Grid, Shown};
use crate::job::{Split, Task, list_pages, parse_pages};
use crate::sheets::{Previews, Sheet};
use crate::theme;
use eframe::egui;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq)]
enum Way {
    TakeOut,
    Parts,
    EveryPage,
}

pub struct Splitter {
    way: Way,
    sheets: Vec<Sheet>,
    next_id: u64,
    /// The pages to take out.
    picked: BTreeSet<u64>,
    /// Where a selection with Shift starts.
    anchor: usize,
    /// Places where a new PDF starts, counted from 0.
    cuts: Vec<usize>,
    /// What is in the text field.
    text: String,
    error: Option<String>,
    /// How many pages to put into each part.
    every: usize,
    grid: Grid,
    previews: Previews,
}

impl Default for Splitter {
    fn default() -> Self {
        Splitter {
            way: Way::TakeOut,
            sheets: Vec::new(),
            next_id: 0,
            picked: BTreeSet::new(),
            anchor: 0,
            cuts: Vec::new(),
            text: String::new(),
            error: None,
            every: 2,
            grid: Grid::default(),
            previews: Previews::default(),
        }
    }
}

impl Splitter {
    pub fn update(&mut self, ctx: &egui::Context, list: &List) {
        self.previews.update(ctx);
        let file = list.items.iter().find(|item| item.pages.is_some());
        if self.sheets.first().map(|sheet| sheet.file) != file.map(|item| item.id) {
            let new = |item| Sheet::all_of(item, &mut self.next_id);
            self.sheets = file.map(new).unwrap_or_default();
            self.start_over();
        }
    }

    pub fn is_busy(&self) -> bool {
        self.previews.is_busy()
    }

    fn start_over(&mut self) {
        self.picked.clear();
        self.cuts.clear();
        self.anchor = 0;
        self.write_field();
    }

    fn picked_places(&self) -> Vec<usize> {
        let is_picked = |&place: &usize| self.picked.contains(&self.sheets[place].id);
        (0..self.sheets.len()).filter(is_picked).collect()
    }

    /// Shows what was clicked in the text field.
    fn write_field(&mut self) {
        self.error = None;
        self.text = match self.way {
            Way::TakeOut => list_pages(&self.picked_places()),
            Way::Parts => {
                let starts = self.cuts.iter().map(|cut| (cut + 1).to_string());
                starts.collect::<Vec<_>>().join(", ")
            }
            Way::EveryPage => String::new(),
        };
    }

    fn read_field(&mut self) {
        let places = match parse_pages(&self.text, self.sheets.len()) {
            Ok(places) => places,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        self.error = None;
        if self.way == Way::Parts {
            self.cuts = places.into_iter().filter(|&place| place > 0).collect();
        } else {
            self.picked = places.iter().map(|&place| self.sheets[place].id).collect();
        }
    }

    pub fn draw_options(&mut self, ui: &mut egui::Ui) {
        ui.label(theme::strong("How to split?"));
        for (way, title, about) in [
            (
                Way::TakeOut,
                "Take out pages",
                "Click the pages you want in the new PDF, or drag a box around them.",
            ),
            (
                Way::Parts,
                "Cut into parts",
                "Click the first page of each new PDF.",
            ),
            (Way::EveryPage, "One PDF per page", "In a new folder."),
        ] {
            if theme::choice(ui, self.way == way, title, about).clicked() {
                self.way = way;
                self.write_field();
            }
        }
        if self.way == Way::EveryPage {
            return;
        }
        ui.add_space(6.0);
        let (label, hint) = if self.way == Way::Parts {
            ("New PDFs start at page", "For example 4, 9")
        } else {
            ("Pages to take out", "For example 1-3, 5")
        };
        let label = ui.label(theme::strong(label));
        let field = theme::text_field(&mut self.text, hint);
        if ui.add(field).labelled_by(label.id).changed() {
            self.read_field();
        }
        if let Some(error) = &self.error {
            ui.label(egui::RichText::new(error).color(theme::ALERT).size(13.5));
        }
        let most = self.sheets.len().saturating_sub(1);
        if self.way == Way::Parts && most > 1 {
            ui.horizontal(|ui| {
                ui.label("Or every");
                self.every = self.every.clamp(2, most);
                ui.add(egui::DragValue::new(&mut self.every).range(2..=most));
                ui.label("pages");
                if theme::button(ui, "Cut").clicked() {
                    self.cuts = (1..self.sheets.len())
                        .filter(|place| place.is_multiple_of(self.every))
                        .collect();
                    self.write_field();
                }
            });
        }
    }

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let nothing = BTreeSet::new();
        let shown = Shown {
            sheets: &self.sheets,
            picked: match self.way {
                Way::TakeOut => &self.picked,
                _ => &nothing,
            },
            cuts: match self.way {
                Way::Parts => &self.cuts,
                _ => &[],
            },
            editing: false,
            boxes: self.way == Way::TakeOut,
        };
        let place = match self.grid.draw(ui, &mut self.previews, &shown) {
            Some(Change::Click(place)) => place,
            Some(Change::Pick(pages)) => {
                self.picked = pages;
                self.write_field();
                return;
            }
            _ => return,
        };
        match self.way {
            Way::TakeOut => {
                let id = self.sheets[place].id;
                if ui.input(|i| i.modifiers.shift) {
                    let range = self.anchor.min(place)..=self.anchor.max(place);
                    let pages = self.sheets[range].iter().map(|sheet| sheet.id);
                    self.picked.extend(pages);
                } else if !self.picked.remove(&id) {
                    self.picked.insert(id);
                }
                self.anchor = place;
            }
            Way::Parts if place > 0 => match self.cuts.binary_search(&place) {
                Ok(at) => drop(self.cuts.remove(at)),
                Err(at) => self.cuts.insert(at, place),
            },
            _ => return,
        }
        self.write_field();
    }

    /// What to do, or what is still missing.
    pub fn task(&self) -> Result<Task, &'static str> {
        if self.error.is_some() {
            return Err("Check the page numbers.");
        }
        match self.way {
            Way::TakeOut if self.picked.is_empty() => Err("Click the pages you want."),
            Way::TakeOut => Ok(Task::TakeOut(self.picked_places())),
            Way::Parts if self.cuts.is_empty() => Err("Click where a new PDF starts."),
            Way::Parts => Ok(Task::Split(Split::At(self.cuts.clone()))),
            Way::EveryPage if self.sheets.len() < 2 => Err("This PDF has only one page."),
            Way::EveryPage => Ok(Task::Split(Split::EveryPage)),
        }
    }

    pub fn button(&self) -> String {
        let count = self.sheets.len();
        let (n, what) = match self.way {
            Way::TakeOut => (self.picked.len(), "page"),
            Way::Parts => (self.cuts.len() + 1, "PDF"),
            Way::EveryPage => (count, "PDF"),
        };
        match n {
            0 => "Save".to_owned(),
            1 => format!("Save 1 {what}"),
            _ => format!("Save {n} {what}s"),
        }
    }
}
