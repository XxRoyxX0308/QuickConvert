//! All pages next to each other, to click and drag.

use crate::sheets::{self, Previews, Sheet, View};
use crate::theme::{self, bold, regular};
use eframe::egui::{
    self, Align2, Key, Modifiers, Pos2, Rect, Role, Sense, Stroke, StrokeKind, Vec2, WidgetInfo,
    pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::BTreeSet;

const CELL: Vec2 = vec2(142.0, 198.0);

pub enum Change {
    Click(usize),
    /// Show this page big.
    Open(usize),
    Turn(usize),
    Remove(usize),
    /// Move a page to the gap before the page that is there now.
    Move(usize, usize),
    /// Pick exactly these pages.
    Pick(BTreeSet<u64>),
}

/// What to show.
pub struct Shown<'a> {
    pub sheets: &'a [Sheet],
    pub picked: &'a BTreeSet<u64>,
    /// Places where a new PDF starts, in order.
    pub cuts: &'a [usize],
    /// Whether pages can be moved, turned and removed.
    pub editing: bool,
    /// Whether a box can be drawn around pages to pick them.
    pub boxes: bool,
}

/// A box that is being drawn around pages.
struct Lasso {
    /// Where it starts, seen from the upper left corner of all pages.
    start: Vec2,
    /// What was picked before.
    before: BTreeSet<u64>,
    /// A finger moves everything instead, as everywhere else.
    is_finger: bool,
}

#[derive(Default)]
pub struct Grid {
    /// The page that is being dragged.
    moving: Option<u64>,
    /// Where the mouse was pressed to draw a box.
    pressed: Option<Pos2>,
    lasso: Option<Lasso>,
}

impl Grid {
    /// Whether the mouse is doing something right now.
    pub fn is_dragging(&self) -> bool {
        self.moving.is_some() || self.lasso.is_some()
    }

    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        previews: &mut Previews,
        shown: &Shown,
    ) -> Option<Change> {
        let count = shown.sheets.len();
        let columns = ((ui.available_width() / CELL.x) as usize).max(1);
        let rows = count.div_ceil(columns);
        let free = (ui.available_width() - columns as f32 * CELL.x).max(0.0);
        let left = ui.max_rect().left() + free / 2.0;
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let mut change = None;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            CELL.y,
            rows,
            |ui, visible| {
                let top = ui.cursor().top() - visible.start as f32 * CELL.y;
                let corner = pos2(left, top);
                if shown.boxes {
                    let sense = Sense::CLICK | Sense::DRAG;
                    let empty = ui.interact(ui.clip_rect(), ui.scope_id().with("empty"), sense);
                    if empty.drag_started() {
                        self.pressed = ui.input(|i| i.pointer.press_origin());
                    } else if empty.clicked() && !shown.picked.is_empty() {
                        change = Some(Change::Pick(BTreeSet::new()));
                    }
                }
                for row in visible {
                    let size = vec2(ui.available_width(), CELL.y);
                    let (line, _) = ui.allocate_exact_size(size, Sense::hover());
                    for place in row * columns..((row + 1) * columns).min(count) {
                        let corner = pos2(left + (place % columns) as f32 * CELL.x, line.top());
                        let cell = Rect::from_min_size(corner, CELL);
                        let done = self.draw_page(ui, cell, previews, shown, place);
                        change = done.or(change.take());
                    }
                }
                if let Some(id) = self.moving {
                    let from = shown.sheets.iter().position(|sheet| sheet.id == id);
                    let gap = from.map(|from| {
                        self.drag(ui, corner, (columns, rows, count), from)
                            .map(|gap| Change::Move(from, gap))
                    });
                    match gap {
                        Some(moved) => change = moved.or(change.take()),
                        None => self.moving = None,
                    }
                }
                if let Some(at) = self.pressed.take() {
                    self.lasso = Some(Lasso {
                        start: at - corner,
                        before: shown.picked.clone(),
                        is_finger: ui.input(|i| i.any_touches()),
                    });
                }
                change = self.draw_box(ui, corner, columns, shown).or(change.take());
            },
        );
        change
    }

    /// Shows where a dragged page would go, and returns that place when the mouse lets go.
    /// The page itself can be out of sight by then, so this does not depend on it.
    fn drag(
        &mut self,
        ui: &mut egui::Ui,
        corner: Pos2,
        (columns, rows, count): (usize, usize, usize),
        from: usize,
    ) -> Option<usize> {
        let (pointer, is_down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let cancelled = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let (Some(pointer), false) = (pointer, cancelled) else {
            self.moving = None;
            return None;
        };
        ui.set_cursor_icon(egui::CursorIcon::Grabbing);
        // The gap between two pages that is closest to the pointer.
        let at = (pointer - corner) / CELL;
        let row = at.y.floor().clamp(0.0, rows.saturating_sub(1) as f32) as usize;
        let column = at.x.round().clamp(0.0, columns as f32) as usize;
        let gap = (row * columns + column).min(count);
        if gap != from && gap != from + 1 {
            let column = gap - row * columns;
            let bar = corner + vec2(column as f32 * CELL.x, row as f32 * CELL.y);
            let stroke = Stroke::new(3.0, theme::CARBON);
            ui.painter()
                .vline(bar.x, bar.y + 6.0..=bar.y + CELL.y - 6.0, stroke);
        }
        if !is_down {
            self.moving = None;
            return Some(gap);
        }
        // Scrolls when the pointer gets close to the upper or lower end.
        ui.scroll_to_rect(Rect::from_center_size(pointer, vec2(1.0, 90.0)), None);
        ui.ctx().request_repaint();
        None
    }

    /// Picks all pages that the box touches, in addition to those that were picked before.
    fn draw_box(
        &mut self,
        ui: &mut egui::Ui,
        corner: Pos2,
        columns: usize,
        shown: &Shown,
    ) -> Option<Change> {
        let lasso = self.lasso.as_ref()?;
        let (pointer, by, is_down) = ui.input(|i| {
            let mouse = &i.pointer;
            let place = mouse.interact_pos();
            (place, mouse.delta(), mouse.primary_down())
        });
        let is_cancelled = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let mut picked = lasso.before.clone();
        if lasso.is_finger {
            let by = vec2(0.0, by.y);
            ui.scroll_with_delta_animation(by, egui::style::ScrollAnimation::none());
        } else if let (Some(pointer), false) = (pointer, is_cancelled) {
            let area = Rect::from_two_pos(corner + lasso.start, pointer);
            for (place, sheet) in shown.sheets.iter().enumerate() {
                let at = vec2((place % columns) as f32, (place / columns) as f32);
                let cell = Rect::from_min_size(corner + at * CELL, CELL);
                if cell.intersects(area) && paper(sheet, cell).rect.intersects(area) {
                    picked.insert(sheet.id);
                }
            }
            if is_down {
                let fill = theme::CARBON.gamma_multiply(0.12);
                let stroke = Stroke::new(1.0, theme::CARBON);
                ui.painter().rect(area, 2, fill, stroke, StrokeKind::Inside);
                // Goes on when the pointer gets to the upper or lower end.
                ui.scroll_to_rect(Rect::from_center_size(pointer, vec2(1.0, 40.0)), None);
                ui.ctx().request_repaint();
            }
        }
        if !is_down || is_cancelled {
            self.lasso = None;
        }
        if picked == *shown.picked {
            return None;
        }
        ui.ctx().request_repaint();
        Some(Change::Pick(picked))
    }

    fn draw_page(
        &mut self,
        ui: &mut egui::Ui,
        cell: Rect,
        previews: &mut Previews,
        shown: &Shown,
        place: usize,
    ) -> Option<Change> {
        let sheet = &shown.sheets[place];
        let picked = shown.picked.contains(&sheet.id);
        let preview = previews.get(ui.ctx(), sheet);
        let whole = cell;
        let cell = cell.shrink(5.0);
        let sense = if shown.editing || shown.boxes {
            Sense::click_and_drag()
        } else {
            Sense::click()
        };
        let id = ui.scope_id().with(("page", sheet.id));
        let mut response = ui.interact(cell, id, sense);
        let number = place + 1;
        let name = format!("Page {number}");
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, picked, &name));
        if sheet.page != place {
            response = response.on_hover_text(format!("Page {} of {}", sheet.page + 1, sheet.name));
        }
        let mut change = None;
        if shown.editing && response.double_clicked() {
            change = Some(Change::Open(place));
        } else if response.clicked() {
            change = Some(Change::Click(place));
        }
        let view = paper(sheet, whole);
        if response.drag_started() {
            let origin = ui.input(|i| i.pointer.press_origin());
            // Paper can be moved. Next to it, a box starts, as long as the page is not picked.
            if shown.editing && (picked || origin.is_some_and(|at| view.rect.contains(at))) {
                self.moving = Some(sheet.id);
            } else {
                self.pressed = origin;
            }
        }

        let is_picked_too = |id: u64| picked && shown.picked.contains(&id);
        let is_moving = self
            .moving
            .is_some_and(|id| id == sheet.id || is_picked_too(id));
        let painter = ui.painter();
        let stroke = |width| Stroke::new(width, theme::CARBON);
        if picked {
            painter.rect(cell, 8, theme::CARBON_WASH, stroke(2.0), StrokeKind::Inside);
        } else if response.hovered() || is_moving {
            painter.rect_stroke(cell, 8, stroke(1.0), StrokeKind::Inside);
        }
        let strength = if is_moving { 0.35 } else { 1.0 };
        let texture = preview.as_ref();
        sheets::paint(painter, &view, sheet, &sheet.marks, texture, strength);
        if picked {
            let corner = cell.right_top() + vec2(-15.0, 15.0);
            crate::drawings::check(painter, corner, 10.0, theme::CARBON);
        }

        let below = cell.bottom() - 17.0;
        let color = if picked {
            theme::CARBON
        } else {
            theme::INK_SOFT
        };
        let middle = pos2(cell.center().x, below);
        painter.text(middle, Align2::CENTER_CENTER, number, regular(14.0), color);
        // Says where every new PDF starts, once there is more than one.
        let part = shown.cuts.binary_search(&place);
        if part.is_ok() || place == 0 && !shown.cuts.is_empty() {
            let text = format!("PDF {}", part.map_or(1, |part| part + 2));
            let text = painter.layout_no_wrap(text, bold(12.5), theme::SHEET);
            let chip =
                Rect::from_min_size(cell.min + vec2(4.0, 4.0), text.size() + vec2(14.0, 6.0));
            painter.rect_filled(chip, 6, theme::CARBON);
            painter.galley(chip.min + vec2(7.0, 3.0), text, theme::SHEET);
            if part.is_ok() {
                let line = [whole.left_top(), whole.left_bottom()];
                painter.extend(egui::Shape::dashed_line(&line, stroke(2.0), 7.0, 5.0));
            }
        }
        if shown.editing {
            let spot = |x: f32| Rect::from_center_size(pos2(x, below), Vec2::splat(26.0));
            let (left, right) = (spot(cell.left() + 19.0), spot(cell.right() - 19.0));
            let turn = format!("Turn page {number}");
            if theme::icon_button_at(ui, left, icon::ARROW_CLOCKWISE, &turn).clicked() {
                change = Some(Change::Turn(place));
            }
            // There has to be something left to save.
            let remove = format!("Remove page {number}");
            if shown.sheets.len() > 1
                && theme::icon_button_at(ui, right, icon::X, &remove).clicked()
            {
                change = Some(Change::Remove(place));
            }
        }
        theme::focus_ring(ui, &response);
        change
    }
}

/// Where the page itself goes in its cell.
fn paper(sheet: &Sheet, cell: Rect) -> View {
    let (above, below) = (vec2(14.0, 14.0), vec2(14.0, 39.0));
    View::fit(
        sheet,
        Rect::from_min_max(cell.min + above, cell.max - below),
    )
}
