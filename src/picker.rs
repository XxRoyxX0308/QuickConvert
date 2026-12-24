//! Choosing pages by looking at them.

use crate::Result;
use crate::files::{READERS, to_egui};
use crate::job::{list_pages, parse_pages};
use crate::render::Pages;
use crate::theme::{self, regular};
use eframe::egui::{
    self, Align2, ColorImage, Rect, Role, Sense, Stroke, StrokeKind, TextureHandle, Vec2,
    WidgetInfo, pos2, vec2,
};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

const CELL: Vec2 = vec2(142.0, 192.0);
/// Longest side of a page preview in pixels.
const PREVIEW: f32 = 260.0;
/// Few pages are drawn at the same time, so that fast scrolling does not leave a long queue.
const AT_ONCE: usize = 6;

enum Answer {
    Opened(Result<Arc<Pages>>),
    Drawn(usize, Result<ColorImage>),
}

pub struct Picker {
    pages: Option<Arc<Pages>>,
    /// `None` means that the page is being drawn, or cannot be drawn.
    previews: HashMap<usize, Option<TextureHandle>>,
    drawing: usize,
    chosen: BTreeSet<usize>,
    /// Where a selection with Shift starts.
    anchor: usize,
    text: String,
    pub error: Option<String>,
    answers: (Sender<Answer>, Receiver<Answer>),
}

impl Picker {
    pub fn open(ctx: &egui::Context, path: PathBuf) -> Picker {
        let answers = channel();
        let (tx, ctx) = (answers.0.clone(), ctx.clone());
        READERS.spawn(move || {
            let _ = tx.send(Answer::Opened(Pages::open(&path).map(Arc::new)));
            ctx.request_repaint();
        });
        Picker {
            pages: None,
            previews: HashMap::new(),
            drawing: 0,
            chosen: BTreeSet::new(),
            anchor: 0,
            text: String::new(),
            error: None,
            answers,
        }
    }

    pub fn update(&mut self, ctx: &egui::Context) {
        while let Ok(answer) = self.answers.1.try_recv() {
            match answer {
                // The list of files shows the reason if this does not work.
                Answer::Opened(pages) => self.pages = pages.ok(),
                Answer::Drawn(page, preview) => {
                    self.drawing -= 1;
                    let options = egui::TextureOptions::LINEAR;
                    let load = |image| ctx.load_texture("page", image, options);
                    self.previews.insert(page, preview.ok().map(load));
                }
            }
        }
    }

    pub fn count(&self) -> usize {
        self.pages.as_ref().map_or(0, |pages| pages.count())
    }

    pub fn is_drawing(&self) -> bool {
        self.drawing > 0
    }

    pub fn chosen(&self) -> Vec<usize> {
        self.chosen.iter().copied().collect()
    }

    fn choose(&mut self, pages: BTreeSet<usize>) {
        self.chosen = pages;
        self.text = list_pages(&self.chosen());
        self.error = None;
    }

    /// The field for typing page numbers, and buttons for all and none.
    pub fn draw_field(&mut self, ui: &mut egui::Ui) {
        let label = ui.label(theme::strong("Pages"));
        let field = egui::TextEdit::singleline(&mut self.text)
            .hint_text("for example 1-3, 5")
            .margin(egui::Margin::symmetric(10, 7))
            .desired_width(f32::INFINITY);
        let response = ui.add(field).labelled_by(label.id);
        if response.changed() {
            match parse_pages(&self.text, self.count()) {
                Ok(pages) => {
                    self.chosen = pages.into_iter().collect();
                    self.error = None;
                }
                Err(error) => self.error = Some(error),
            }
        }
        if let Some(error) = &self.error {
            ui.label(egui::RichText::new(error).color(theme::ALERT).size(13.5));
        }
        ui.horizontal(|ui| {
            if theme::button(ui, "Pick all").clicked() {
                self.choose((0..self.count()).collect());
            }
            if theme::button(ui, "Pick none").clicked() {
                self.choose(BTreeSet::new());
            }
        });
    }

    /// All pages. They can be clicked if `can_pick`.
    pub fn draw(&mut self, ui: &mut egui::Ui, can_pick: bool) {
        let Some(pages) = self.pages.clone() else {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        };
        let count = pages.count();
        let columns = ((ui.available_width() / CELL.x) as usize).max(1);
        let left =
            ui.max_rect().left() + (ui.available_width() - columns as f32 * CELL.x).max(0.0) / 2.0;
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            CELL.y,
            count.div_ceil(columns),
            |ui, rows| {
                for row in rows {
                    let (line, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), CELL.y), Sense::hover());
                    for page in
                        (row * columns..(row + 1) * columns).take_while(|&page| page < count)
                    {
                        let corner = pos2(left + (page % columns) as f32 * CELL.x, line.top());
                        let cell = Rect::from_min_size(corner, CELL).shrink(5.0);
                        self.draw_page(ui, cell, &pages, page, can_pick);
                    }
                }
            },
        );
    }

    fn draw_page(
        &mut self,
        ui: &mut egui::Ui,
        cell: Rect,
        pages: &Arc<Pages>,
        page: usize,
        can_pick: bool,
    ) {
        let sense = if can_pick {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(cell, ui.scope_id().with(("page", page)), sense);
        let chosen = can_pick && self.chosen.contains(&page);
        let name = format!("Page {}", page + 1);
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, can_pick, chosen, &name));
        if response.clicked() {
            let mut chosen = self.chosen.clone();
            if ui.input(|i| i.modifiers.shift) {
                chosen.extend(self.anchor.min(page)..=self.anchor.max(page));
            } else if !chosen.remove(&page) {
                chosen.insert(page);
            }
            self.anchor = page;
            self.choose(chosen);
        }
        if !self.previews.contains_key(&page) && self.drawing < AT_ONCE {
            self.drawing += 1;
            self.previews.insert(page, None);
            let (tx, ctx, pages) = (self.answers.0.clone(), ui.ctx().clone(), pages.clone());
            READERS.spawn(move || {
                let preview = pages
                    .draw_small(page, PREVIEW)
                    .map(|image| to_egui(&image.into()));
                let _ = tx.send(Answer::Drawn(page, preview));
                ctx.request_repaint();
            });
        }

        let chosen = can_pick && self.chosen.contains(&page);
        let painter = ui.painter();
        if chosen {
            painter.rect(
                cell,
                8,
                theme::CARBON_WASH,
                Stroke::new(2.0, theme::CARBON),
                StrokeKind::Inside,
            );
        } else if response.hovered() && can_pick {
            painter.rect_stroke(cell, 8, Stroke::new(1.0, theme::CARBON), StrokeKind::Inside);
        }
        let number = pos2(cell.center().x, cell.bottom() - 14.0);
        let color = if chosen {
            theme::CARBON
        } else {
            theme::INK_SOFT
        };
        painter.text(
            number,
            Align2::CENTER_CENTER,
            page + 1,
            regular(14.0),
            color,
        );

        let room = Rect::from_min_max(cell.min + vec2(9.0, 9.0), cell.max - vec2(9.0, 28.0));
        let (width, height) = pages.size(page);
        let size = vec2(width, height) * (room.width() / width).min(room.height() / height);
        let sheet = Rect::from_center_size(room.center(), size);
        painter.rect(
            sheet,
            0,
            theme::SHEET,
            Stroke::new(1.0, theme::LINE),
            StrokeKind::Outside,
        );
        if let Some(Some(preview)) = self.previews.get(&page) {
            egui::Image::new(preview).paint_at(ui, sheet);
        }
        if chosen {
            crate::drawings::check(
                ui.painter(),
                cell.right_top() + vec2(-15.0, 15.0),
                10.0,
                theme::CARBON,
            );
        }
        theme::focus_ring(ui, &response);
    }
}
