//! The list of files a tool works on.

use crate::drawings::thumbnail;
use crate::output::{file_name, size_label};
use crate::render::Pages;
use crate::theme::{self, bold, regular};
use crate::tool::{Kind, Tool, sort_naturally};
use crate::{Result, images};
use eframe::egui::{
    self, Align2, ColorImage, Rect, Sense, Stroke, StrokeKind, TextureHandle, UiBuilder, pos2, vec2,
};
use egui_phosphor::regular as icon;
use image::DynamicImage;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::mpsc::{Receiver, Sender, channel};

const ROW: f32 = 74.0;
const GAP: f32 = 8.0;
/// Longest side of a preview in pixels, enough for sharp screens.
const PREVIEW: u32 = 128;

/// Reads files for the window. Only a few at a time, because big photos need a lot of memory.
pub static READERS: LazyLock<rayon::ThreadPool> = LazyLock::new(|| {
    rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .expect("threads can be started")
});

pub struct Item {
    id: u64,
    pub path: PathBuf,
    size: u64,
    pub state: State,
}

pub enum State {
    Reading,
    Ready {
        about: String,
        preview: TextureHandle,
    },
    Broken(String),
}

struct Answer {
    id: u64,
    result: Result<(String, ColorImage)>,
}

pub struct List {
    pub items: Vec<Item>,
    next_id: u64,
    answers: (Sender<Answer>, Receiver<Answer>),
}

impl Default for List {
    fn default() -> Self {
        List {
            items: Vec::new(),
            next_id: 0,
            answers: channel(),
        }
    }
}

impl List {
    /// Adds the files that fit the tool. Returns a sentence about those that do not.
    pub fn add(&mut self, ctx: &egui::Context, tool: Tool, paths: Vec<PathBuf>) -> Option<String> {
        let kind = tool.takes();
        let (mut fitting, others): (Vec<PathBuf>, Vec<PathBuf>) = inside_folders(paths)
            .into_iter()
            .partition(|path| Kind::of(path) == Some(kind));
        sort_naturally(&mut fitting);
        let mut note = match others.as_slice() {
            [] => None,
            [one] => Some(format!(
                "{} was left out. {} only takes {}s.",
                file_name(one),
                tool.name(),
                kind_name(kind)
            )),
            _ => Some(format!(
                "{} files were left out. {} only takes {}s.",
                others.len(),
                tool.name(),
                kind_name(kind)
            )),
        };
        if !tool.takes_many() && !fitting.is_empty() {
            if fitting.len() > 1 {
                note = Some(format!("{} works on one PDF at a time.", tool.name()));
                fitting.truncate(1);
            }
            self.items.clear();
        }
        for path in fitting {
            // Twice the same file only makes sense where files are put together.
            if !tool.ordered() && self.items.iter().any(|item| item.path == path) {
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            let size = std::fs::metadata(&path).map_or(0, |m| m.len());
            self.items.push(Item {
                id,
                path: path.clone(),
                size,
                state: State::Reading,
            });
            let (tx, ctx) = (self.answers.0.clone(), ctx.clone());
            READERS.spawn(move || {
                let work = std::panic::AssertUnwindSafe(|| inspect(&path, kind));
                let result = std::panic::catch_unwind(work)
                    .unwrap_or_else(|_| Err("This file cannot be read.".to_owned()));
                let _ = tx.send(Answer { id, result });
                ctx.request_repaint();
            });
        }
        note
    }

    /// Takes in what the readers found out.
    pub fn update(&mut self, ctx: &egui::Context) {
        while let Ok(Answer { id, result }) = self.answers.1.try_recv() {
            let Some(item) = self.items.iter_mut().find(|item| item.id == id) else {
                continue;
            };
            item.state = match result {
                Ok((about, preview)) => {
                    let options = egui::TextureOptions::LINEAR;
                    State::Ready {
                        about,
                        preview: ctx.load_texture("preview", preview, options),
                    }
                }
                Err(error) => State::Broken(error),
            };
        }
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.items.iter().map(|item| item.path.clone()).collect()
    }

    pub fn is_reading(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item.state, State::Reading))
    }

    pub fn has_broken(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item.state, State::Broken(_)))
    }

    pub fn draw(&mut self, ui: &mut egui::Ui, tool: Tool) {
        ui.spacing_mut().item_spacing.y = GAP;
        let top = ui.cursor().top();
        let count = self.items.len();
        let mut change = None;
        let mut dragged = None;
        for (index, item) in self.items.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(
                vec2(ui.available_width(), ROW),
                // Not for the keyboard, which has the arrow buttons.
                if tool.ordered() && count > 1 {
                    Sense::CLICK | Sense::DRAG
                } else {
                    Sense::hover()
                },
            );
            if response.dragged() || response.drag_stopped() {
                dragged = Some((index, response.drag_stopped()));
            }
            if response.contains_pointer() && tool.ordered() && count > 1 {
                ui.set_cursor_icon(egui::CursorIcon::Grab);
            }
            if ui.is_rect_visible(rect) {
                draw_row(
                    ui,
                    rect,
                    item,
                    tool,
                    index,
                    count,
                    response.dragged(),
                    &mut change,
                );
            }
        }
        if let Some((from, dropped)) = dragged {
            ui.set_cursor_icon(egui::CursorIcon::Grabbing);
            // The place between rows that is closest to the pointer.
            let y = ui.input(|i| i.pointer.latest_pos()).map_or(top, |p| p.y);
            let gap = ((y - top) / (ROW + GAP)).round().clamp(0.0, count as f32) as usize;
            let to = if gap > from { gap - 1 } else { gap };
            if to != from {
                let y = top + gap as f32 * (ROW + GAP) - GAP / 2.0;
                let area = ui.max_rect();
                ui.painter()
                    .hline(area.x_range(), y, Stroke::new(3.0, theme::CARBON));
                if dropped {
                    change = Some(Change::Move(from, to));
                }
            }
            ui.scroll_to_rect(
                Rect::from_center_size(pos2(ui.max_rect().center().x, y), vec2(1.0, 40.0)),
                None,
            );
        }
        match change {
            Some(Change::Move(from, to)) => {
                let item = self.items.remove(from);
                self.items.insert(to, item);
            }
            Some(Change::Remove(index)) => {
                self.items.remove(index);
            }
            None => {}
        }
    }
}

enum Change {
    Move(usize, usize),
    Remove(usize),
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    ui: &mut egui::Ui,
    rect: Rect,
    item: &Item,
    tool: Tool,
    index: usize,
    count: usize,
    dragged: bool,
    change: &mut Option<Change>,
) {
    let broken = matches!(item.state, State::Broken(_));
    let (edge, width) = match (dragged, broken) {
        (true, _) => (theme::CARBON, 2.0),
        (_, true) => (theme::ALERT, 1.5),
        _ => (theme::LINE, 1.0),
    };
    let stroke = Stroke::new(width, edge);
    ui.painter()
        .rect(rect, 8, theme::SHEET, stroke, StrokeKind::Inside);
    let middle = rect.center().y;
    let mut left = rect.left() + 14.0;
    if tool.ordered() {
        let number = (index + 1).to_string();
        let place = pos2(left + 10.0, middle);
        ui.painter().text(
            place,
            Align2::CENTER_CENTER,
            number,
            bold(15.0),
            theme::INK_SOFT,
        );
        left += 34.0;
    }
    let preview = match &item.state {
        State::Ready { preview, .. } => Some(preview),
        _ => None,
    };
    let place = Rect::from_center_size(pos2(left + 27.0, middle), vec2(54.0, 58.0));
    thumbnail(ui, place, tool.takes(), preview);
    left += 70.0;

    let mut buttons = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(vec2(12.0, 0.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    buttons.spacing_mut().item_spacing.x = 2.0;
    let name = file_name(&item.path);
    if theme::icon_button(&mut buttons, icon::X, &format!("Remove {name}")).clicked() {
        *change = Some(Change::Remove(index));
    }
    if tool.ordered() && count > 1 {
        let mut arrow = |icon, name: String, possible: bool, to: usize| {
            buttons.add_enabled_ui(possible, |ui| {
                if theme::icon_button(ui, icon, &name).clicked() {
                    *change = Some(Change::Move(index, to));
                }
            });
        };
        arrow(
            icon::ARROW_DOWN,
            format!("Move {name} down"),
            index + 1 < count,
            index + 1,
        );
        arrow(
            icon::ARROW_UP,
            format!("Move {name} up"),
            index > 0,
            index.saturating_sub(1),
        );
    }

    let right = buttons.min_rect().left() - 10.0;
    let about = match &item.state {
        State::Reading => "Reading...".to_owned(),
        State::Ready { about, .. } => format!("{about}, {}", size_label(item.size)),
        State::Broken(error) => error.clone(),
    };
    let color = if broken {
        theme::ALERT
    } else {
        theme::INK_SOFT
    };
    line(
        ui,
        pos2(left, middle - 11.0),
        right - left,
        &name,
        bold(15.0),
        theme::INK,
    );
    line(
        ui,
        pos2(left, middle + 11.0),
        right - left,
        &about,
        regular(13.5),
        color,
    );
}

/// One line of text that ends with "..." if there is not enough room.
pub fn line(
    ui: &mut egui::Ui,
    left_center: egui::Pos2,
    width: f32,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
) {
    let rect = Rect::from_min_size(left_center - vec2(0.0, 11.0), vec2(width.max(20.0), 22.0));
    let mut line = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    line.add(egui::Label::new(egui::RichText::new(text).font(font).color(color)).truncate());
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Pdf => "PDF",
        Kind::Image => "image",
    }
}

/// Replaces folders by the files that are directly inside, as far as ConvertDesk knows them.
pub fn inside_folders(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for path in paths {
        if let Ok(entries) = std::fs::read_dir(&path) {
            let inside = entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path());
            files.extend(inside.filter(|path| path.is_file() && Kind::of(path).is_some()));
        } else {
            files.push(path);
        }
    }
    files
}

/// Finds out what to show about a file: "12 pages" or "4000 x 3000", and a preview.
fn inspect(path: &Path, kind: Kind) -> Result<(String, ColorImage)> {
    let (about, preview) = match kind {
        Kind::Pdf => {
            let pages = Pages::open(path)?;
            let count = pages.count();
            let about = if count == 1 {
                "1 page".to_owned()
            } else {
                format!("{count} pages")
            };
            (about, pages.draw_small(0, PREVIEW as f32)?.into())
        }
        Kind::Image => {
            let picture = images::decode(&images::read(path)?)?;
            let orientation = picture.orientation;
            let side = PREVIEW.min(picture.image.width().max(picture.image.height()));
            let mut small = picture.image.thumbnail(side, side);
            let (mut width, mut height) = (picture.image.width(), picture.image.height());
            small.apply_orientation(orientation);
            if (small.width() > small.height()) != (width > height) {
                (width, height) = (height, width);
            }
            (format!("{width} x {height} pixels"), small)
        }
    };
    Ok((about, to_egui(&preview)))
}

pub fn to_egui(image: &DynamicImage) -> ColorImage {
    let size = [image.width() as usize, image.height() as usize];
    ColorImage::from_rgba_unmultiplied(size, image.to_rgba8().as_raw())
}
