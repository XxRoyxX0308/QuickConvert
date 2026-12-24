//! Choosing, turning, moving and removing pages by looking at them.

use crate::Result;
use crate::files::{READERS, to_egui};
use crate::job::{Input, list_pages, parse_pages};
use crate::pdf::PageEdit;
use crate::render::Pages;
use crate::theme::{self, regular};
use eframe::egui::{
    self, Align2, ColorImage, Key, Rect, Role, Sense, Stroke, StrokeKind, TextureHandle, Vec2,
    WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

const CELL: Vec2 = vec2(142.0, 198.0);
/// Longest side of a page preview in pixels.
const PREVIEW: f32 = 260.0;
/// Few pages are drawn at the same time, so that fast scrolling does not leave a long queue.
const AT_ONCE: usize = 6;

enum Answer {
    Opened(Result<Arc<Pages>>),
    Drawn(usize, Result<ColorImage>),
}

enum Change {
    Click(usize),
    Turn(usize),
    Remove(usize),
}

/// Pages are called by their number in the original all the time, even after moving them.
pub struct Editor {
    pages: Option<Arc<Pages>>,
    /// `None` means that the page is being drawn, or cannot be drawn.
    previews: HashMap<usize, Option<TextureHandle>>,
    drawing: usize,
    /// All pages that are not removed, in their new order.
    order: Vec<PageEdit>,
    /// Only these pages are saved. If there are none, all are.
    chosen: BTreeSet<usize>,
    /// Where a selection with Shift starts.
    anchor: usize,
    /// The place of the page that is being dragged.
    moving: Option<usize>,
    text: String,
    pub error: Option<String>,
    answers: (Sender<Answer>, Receiver<Answer>),
}

impl Editor {
    pub fn open(ctx: &egui::Context, file: Input) -> Editor {
        let answers = channel();
        let (tx, ctx) = (answers.0.clone(), ctx.clone());
        READERS.spawn(move || {
            let pages = Pages::open(&file.path, &file.password).map(Arc::new);
            let _ = tx.send(Answer::Opened(pages));
            ctx.request_repaint();
        });
        Editor {
            pages: None,
            previews: HashMap::new(),
            drawing: 0,
            order: Vec::new(),
            chosen: BTreeSet::new(),
            anchor: 0,
            moving: None,
            text: String::new(),
            error: None,
            answers,
        }
    }

    pub fn update(&mut self, ctx: &egui::Context) {
        while let Ok(answer) = self.answers.1.try_recv() {
            match answer {
                Answer::Opened(Ok(pages)) => {
                    self.pages = Some(pages);
                    self.start_over();
                }
                Answer::Opened(Err(error)) => self.error = Some(error),
                Answer::Drawn(page, preview) => {
                    self.drawing -= 1;
                    let options = egui::TextureOptions::LINEAR;
                    let load = |image| ctx.load_texture("page", image, options);
                    self.previews.insert(page, preview.ok().map(load));
                }
            }
        }
    }

    pub fn is_busy(&self) -> bool {
        self.drawing > 0 || self.pages.is_none() && self.error.is_none()
    }

    /// Number of pages in the original.
    pub fn count(&self) -> usize {
        self.pages.as_ref().map_or(0, |pages| pages.count())
    }

    /// The pages to save.
    pub fn result(&self) -> Vec<PageEdit> {
        let stays = |edit: &&PageEdit| self.chosen.is_empty() || self.chosen.contains(&edit.page);
        self.order.iter().filter(stays).copied().collect()
    }

    /// Whether the pages are still all there, just as they were.
    pub fn is_unchanged(&self) -> bool {
        self.result() == untouched(self.count())
    }

    fn start_over(&mut self) {
        self.order = untouched(self.count());
        self.choose(BTreeSet::new());
    }

    fn choose(&mut self, pages: BTreeSet<usize>) {
        self.chosen = pages;
        self.text = list_pages(&self.chosen.iter().copied().collect::<Vec<_>>());
        self.error = None;
    }

    fn read_field(&mut self) {
        let pages = parse_pages(&self.text, self.count()).and_then(|pages| {
            let is_there = |page: &usize| self.order.iter().any(|edit| edit.page == *page);
            match pages.iter().find(|page| !is_there(page)) {
                Some(page) => Err(format!("You removed page {}", page + 1)),
                None => Ok(pages),
            }
        });
        match pages {
            Ok(pages) => {
                self.chosen = pages.into_iter().collect();
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// The settings next to the pages.
    pub fn draw_options(&mut self, ui: &mut egui::Ui) {
        let label = ui.label(theme::strong("Pages to keep"));
        let field = egui::TextEdit::singleline(&mut self.text)
            .hint_text("All, or for example 1-3, 5")
            .margin(egui::Margin::symmetric(10, 7))
            .desired_width(f32::INFINITY);
        if ui.add(field).labelled_by(label.id).changed() {
            self.read_field();
        }
        if let Some(error) = &self.error {
            ui.label(egui::RichText::new(error).color(theme::ALERT).size(13.5));
        }
        ui.add_space(4.0);
        ui.label(theme::strong("Turn all pages"));
        ui.horizontal(|ui| {
            for (symbol, name, turn) in [
                (icon::ARROW_COUNTER_CLOCKWISE, "Left", 270),
                (icon::ARROW_CLOCKWISE, "Right", 90),
            ] {
                if theme::button(ui, &format!("{symbol}  {name}")).clicked() {
                    for edit in &mut self.order {
                        edit.turn = (edit.turn + turn) % 360;
                    }
                }
            }
            let is_changed = !self.is_unchanged() || self.error.is_some();
            let undo = ui.add_enabled_ui(is_changed, |ui| theme::button(ui, "Undo all"));
            if undo.inner.clicked() {
                self.start_over();
            }
        });
    }

    /// All pages, to click and drag.
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let Some(pages) = self.pages.clone() else {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        };
        let columns = ((ui.available_width() / CELL.x) as usize).max(1);
        let rows = self.order.len().div_ceil(columns);
        let free = (ui.available_width() - columns as f32 * CELL.x).max(0.0);
        let left = ui.max_rect().left() + free / 2.0;
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let mut change = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show_rows(ui, CELL.y, rows, |ui, shown| {
                let mut top = ui.cursor().top();
                for row in shown {
                    let size = vec2(ui.available_width(), CELL.y);
                    let (line, _) = ui.allocate_exact_size(size, Sense::hover());
                    top = line.top() - row as f32 * CELL.y;
                    for place in row * columns..((row + 1) * columns).min(self.order.len()) {
                        let corner = pos2(left + (place % columns) as f32 * CELL.x, line.top());
                        let cell = Rect::from_min_size(corner, CELL).shrink(5.0);
                        self.draw_page(ui, cell, &pages, place, &mut change);
                    }
                }
                self.drag(ui, pos2(left, top), columns, rows);
            });
        match change {
            Some(Change::Click(place)) => {
                let page = self.order[place].page;
                let mut chosen = self.chosen.clone();
                let start = self.order.iter().position(|edit| edit.page == self.anchor);
                if ui.input(|i| i.modifiers.shift)
                    && let Some(start) = start
                {
                    let range = &self.order[start.min(place)..=start.max(place)];
                    chosen.extend(range.iter().map(|edit| edit.page));
                } else if !chosen.remove(&page) {
                    chosen.insert(page);
                }
                self.anchor = page;
                self.choose(chosen);
            }
            Some(Change::Turn(place)) => {
                let turn = &mut self.order[place].turn;
                *turn = (*turn + 90) % 360;
            }
            Some(Change::Remove(place)) => {
                let page = self.order.remove(place).page;
                let mut chosen = self.chosen.clone();
                chosen.remove(&page);
                self.choose(chosen);
            }
            None => {}
        }
    }

    /// Shows where a dragged page would go, and moves it there when the mouse lets go.
    /// The page itself can be out of sight by then, so this does not depend on it.
    fn drag(&mut self, ui: &mut egui::Ui, corner: egui::Pos2, columns: usize, rows: usize) {
        let Some(from) = self.moving else { return };
        let (pointer, is_down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let (Some(pointer), false) = (pointer, ui.input(|i| i.key_pressed(Key::Escape))) else {
            self.moving = None;
            return;
        };
        ui.set_cursor_icon(egui::CursorIcon::Grabbing);
        // The gap between two pages that is closest to the pointer.
        let at = (pointer - corner) / CELL;
        let row = at.y.floor().clamp(0.0, rows.saturating_sub(1) as f32) as usize;
        let column = at.x.round().clamp(0.0, columns as f32) as usize;
        let gap = (row * columns + column).min(self.order.len());
        let to = if gap > from { gap - 1 } else { gap };
        if to != from {
            let column = gap - row * columns;
            let bar = corner + vec2(column as f32 * CELL.x, row as f32 * CELL.y);
            let stroke = Stroke::new(3.0, theme::CARBON);
            ui.painter()
                .vline(bar.x, bar.y + 6.0..=bar.y + CELL.y - 6.0, stroke);
        }
        if !is_down {
            let edit = self.order.remove(from);
            self.order.insert(to, edit);
            self.moving = None;
            return;
        }
        // Scrolls when the pointer gets close to the upper or lower end.
        ui.scroll_to_rect(Rect::from_center_size(pointer, vec2(1.0, 90.0)), None);
        ui.ctx().request_repaint();
    }

    fn draw_page(
        &mut self,
        ui: &mut egui::Ui,
        cell: Rect,
        pages: &Arc<Pages>,
        place: usize,
        change: &mut Option<Change>,
    ) {
        let PageEdit { page, turn } = self.order[place];
        let id = ui.scope_id().with(("page", page));
        let response = ui.interact(cell, id, Sense::click_and_drag());
        let chosen = self.chosen.contains(&page);
        let name = format!("Page {}", page + 1);
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, chosen, &name));
        if response.clicked() {
            *change = Some(Change::Click(place));
        }
        if response.drag_started() {
            self.moving = Some(place);
        }
        self.request_preview(ui.ctx(), pages, page);

        let is_moving = self.moving == Some(place);
        let painter = ui.painter();
        let stroke = |width| Stroke::new(width, theme::CARBON);
        if chosen {
            painter.rect(cell, 8, theme::CARBON_WASH, stroke(2.0), StrokeKind::Inside);
        } else if response.hovered() || is_moving {
            painter.rect_stroke(cell, 8, stroke(1.0), StrokeKind::Inside);
        }

        let room = Rect::from_min_max(cell.min + vec2(9.0, 9.0), cell.max - vec2(9.0, 34.0));
        let (width, height) = pages.size(page);
        let lying = turn % 180 != 0;
        let (width, height) = if lying {
            (height, width)
        } else {
            (width, height)
        };
        let size = vec2(width, height) * (room.width() / width).min(room.height() / height);
        let sheet = Rect::from_center_size(room.center(), size);
        let edge = Stroke::new(1.0, theme::LINE);
        painter.rect(sheet, 0, theme::SHEET, edge, StrokeKind::Outside);
        if let Some(Some(preview)) = self.previews.get(&page) {
            // Turning happens around the middle, after the page was put there as it is.
            let size = if lying { vec2(size.y, size.x) } else { size };
            let strength = if is_moving { 0.35 } else { 1.0 };
            egui::Image::new(preview)
                .tint(egui::Color32::WHITE.gamma_multiply(strength))
                .rotate((turn as f32).to_radians(), Vec2::splat(0.5))
                .paint_at(ui, Rect::from_center_size(room.center(), size));
        }
        if chosen {
            let corner = cell.right_top() + vec2(-15.0, 15.0);
            crate::drawings::check(ui.painter(), corner, 10.0, theme::CARBON);
        }

        let below = cell.bottom() - 17.0;
        let color = if chosen {
            theme::CARBON
        } else {
            theme::INK_SOFT
        };
        let middle = pos2(cell.center().x, below);
        ui.painter().text(
            middle,
            Align2::CENTER_CENTER,
            page + 1,
            regular(14.0),
            color,
        );
        let spot = |x: f32| Rect::from_center_size(pos2(x, below), Vec2::splat(26.0));
        let turn_name = format!("Turn page {}", page + 1);
        if theme::icon_button_at(
            ui,
            spot(cell.left() + 19.0),
            icon::ARROW_CLOCKWISE,
            &turn_name,
        )
        .clicked()
        {
            *change = Some(Change::Turn(place));
        }
        // There has to be something left to save.
        if self.order.len() > 1 {
            let remove_name = format!("Remove page {}", page + 1);
            if theme::icon_button_at(ui, spot(cell.right() - 19.0), icon::X, &remove_name).clicked()
            {
                *change = Some(Change::Remove(place));
            }
        }
        theme::focus_ring(ui, &response);
    }

    fn request_preview(&mut self, ctx: &egui::Context, pages: &Arc<Pages>, page: usize) {
        if self.previews.contains_key(&page) || self.drawing >= AT_ONCE {
            return;
        }
        self.drawing += 1;
        self.previews.insert(page, None);
        let (tx, ctx, pages) = (self.answers.0.clone(), ctx.clone(), pages.clone());
        READERS.spawn(move || {
            let preview = pages
                .draw_small(page, PREVIEW)
                .map(|image| to_egui(&image.into()));
            let _ = tx.send(Answer::Drawn(page, preview));
            ctx.request_repaint();
        });
    }
}

fn untouched(count: usize) -> Vec<PageEdit> {
    (0..count).map(|page| PageEdit { page, turn: 0 }).collect()
}
