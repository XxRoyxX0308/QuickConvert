//! The list of files a tool works on.

use crate::drawings::thumbnail;
use crate::job::Input;
use crate::output::{file_name, size_label};
use crate::pdf::{self, Paper};
use crate::render::{LOCKED, Pages};
use crate::theme::{self, bold, regular};
use crate::tool::{Kind, Tool, sort_naturally};
use crate::{Result, images};
use eframe::egui::{
    self, Align2, ColorImage, Rect, Sense, Stroke, StrokeKind, TextureHandle, UiBuilder, pos2, vec2,
};
use egui_phosphor::regular as icon;
use image::DynamicImage;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, LazyLock};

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
    /// No other file ever gets the same one.
    pub id: u64,
    pub path: PathBuf,
    kind: Kind,
    size: u64,
    /// The password that opens the file, or an empty text.
    password: String,
    /// What is in the password field.
    typed: String,
    pub state: State,
    /// The open file, for tools that show its pages.
    pub pages: Option<Arc<Pages>>,
}

pub enum State {
    /// Images wait until it is clear how big the pages of the PDFs are.
    Waiting,
    Reading,
    Ready {
        about: String,
        preview: TextureHandle,
    },
    /// Waits for the password. Says whether one was tried already.
    Locked {
        tried: bool,
    },
    Broken(String),
}

struct Answer {
    id: u64,
    /// Whether this is about a password that was just typed.
    tried: bool,
    result: Result<Found>,
}

struct Found {
    about: String,
    preview: ColorImage,
    password: String,
    pages: Option<Arc<Pages>>,
}

pub struct List {
    pub items: Vec<Item>,
    next_id: u64,
    /// Whether the tool shows the pages of the files.
    with_pages: bool,
    /// Passwords that worked, since several files often have the same one. They are only kept
    /// until the window closes.
    passwords: Vec<String>,
    answers: (Sender<Answer>, Receiver<Answer>),
}

impl Default for List {
    fn default() -> Self {
        List {
            items: Vec::new(),
            next_id: 0,
            with_pages: false,
            passwords: Vec::new(),
            answers: channel(),
        }
    }
}

impl List {
    /// Adds the files that fit the tool. Returns a sentence about those that do not.
    pub fn add(&mut self, ctx: &egui::Context, tool: Tool, paths: Vec<PathBuf>) -> Option<String> {
        let (mut fitting, others): (Vec<PathBuf>, Vec<PathBuf>) = inside_folders(paths)
            .into_iter()
            .partition(|path| tool.accepts(path));
        sort_naturally(&mut fitting);
        let what = match tool.takes() {
            [Kind::Pdf] => "PDFs",
            [Kind::Image] => "images",
            _ => "PDFs and images",
        };
        let left_out = match others.as_slice() {
            [] => None,
            [one] => Some(format!("{} was", file_name(one))),
            _ => Some(format!("{} files were", others.len())),
        };
        let mut note =
            left_out.map(|files| format!("{files} left out. {} only takes {what}.", tool.name()));
        if !tool.takes_many() && !fitting.is_empty() {
            if fitting.len() > 1 {
                note = Some(format!("{} works on one PDF at a time.", tool.name()));
                fitting.truncate(1);
            }
            self.items.clear();
        }
        self.with_pages = tool.shows_pages();
        for path in fitting {
            // Twice the same file only makes sense where files are put together.
            if !tool.joins() && self.items.iter().any(|item| item.path == path) {
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            self.items.push(Item {
                id,
                kind: Kind::of(&path).unwrap_or(Kind::Pdf),
                size: std::fs::metadata(&path).map_or(0, |m| m.len()),
                path,
                password: String::new(),
                typed: String::new(),
                state: State::Waiting,
                pages: None,
            });
        }
        self.start_waiting(ctx);
        note
    }

    /// Starts reading new files. Images in the editor get pages like those of the first PDF, so
    /// PDFs come first.
    fn start_waiting(&mut self, ctx: &egui::Context) {
        let waits = |item: &Item| matches!(item.state, State::Waiting);
        for index in 0..self.items.len() {
            let item = &self.items[index];
            if waits(item) && (item.kind == Kind::Pdf || !self.with_pages) {
                self.read(ctx, index, false);
            }
        }
        if !self.is_reading_pdfs() {
            for index in 0..self.items.len() {
                if waits(&self.items[index]) {
                    self.read(ctx, index, false);
                }
            }
        }
    }

    fn is_reading_pdfs(&self) -> bool {
        self.items
            .iter()
            .any(|item| item.kind == Kind::Pdf && matches!(item.state, State::Reading))
    }

    /// Paper for images that become pages.
    fn paper(&self) -> Paper {
        let mut pdfs = self.items.iter().filter(|item| item.kind == Kind::Pdf);
        let first = pdfs.find_map(|item| item.pages.as_ref());
        first.map_or(Paper::A4, |pages| {
            let (width, height) = pages.size(0);
            Paper::like((width as f64, height as f64))
        })
    }

    /// Reads a file in the background, with the passwords that are known.
    fn read(&mut self, ctx: &egui::Context, index: usize, tried: bool) {
        let paper = self.with_pages.then(|| self.paper());
        let item = &mut self.items[index];
        item.state = State::Reading;
        let (id, path, kind) = (item.id, item.path.clone(), item.kind);
        let mut passwords = vec![String::new()];
        if tried {
            passwords.push(item.typed.clone());
        }
        passwords.extend(self.passwords.iter().cloned());
        let (tx, ctx) = (self.answers.0.clone(), ctx.clone());
        READERS.spawn(move || {
            let work = std::panic::AssertUnwindSafe(|| inspect(&path, kind, &passwords, paper));
            let result = std::panic::catch_unwind(work)
                .unwrap_or_else(|_| Err("This file cannot be read.".to_owned()));
            let _ = tx.send(Answer { id, tried, result });
            ctx.request_repaint();
        });
    }

    /// Takes in what the readers found out.
    pub fn update(&mut self, ctx: &egui::Context) {
        while let Ok(Answer { id, tried, result }) = self.answers.1.try_recv() {
            let Some(item) = self.items.iter_mut().find(|item| item.id == id) else {
                continue;
            };
            let mut found_password = false;
            item.state = match result {
                Ok(Found {
                    about,
                    preview,
                    password,
                    pages,
                }) => {
                    item.pages = pages;
                    if !password.is_empty() && !self.passwords.contains(&password) {
                        self.passwords.push(password.clone());
                        found_password = true;
                    }
                    item.password = password;
                    item.typed.clear();
                    let options = egui::TextureOptions::LINEAR;
                    let preview = ctx.load_texture("preview", preview, options);
                    State::Ready { about, preview }
                }
                Err(error) if error == LOCKED => State::Locked { tried },
                Err(error) => State::Broken(error),
            };
            if found_password {
                let locked = |i: &usize| matches!(self.items[*i].state, State::Locked { .. });
                let others: Vec<usize> = (0..self.items.len()).filter(locked).collect();
                for other in others {
                    self.read(ctx, other, false);
                }
            }
        }
        self.start_waiting(ctx);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.items.iter().map(|item| item.path.as_path())
    }

    /// The files with their passwords, to start working on them.
    pub fn inputs(&self) -> Vec<Input> {
        let input = |item: &Item| Input {
            path: item.path.clone(),
            password: item.password.clone(),
            pdf: item.pages.as_ref().map(|pages| pages.bytes.clone()),
        };
        self.items.iter().map(input).collect()
    }

    pub fn is_ready(&self) -> bool {
        let ready = |item: &Item| matches!(item.state, State::Ready { .. });
        !self.items.is_empty() && self.items.iter().all(ready)
    }

    pub fn has_locked(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item.state, State::Locked { .. }))
    }

    pub fn is_reading(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item.state, State::Reading | State::Waiting))
    }

    /// Whether a file needs a password, or cannot be read at all.
    pub fn has_problems(&self) -> bool {
        self.has_locked() || self.has_broken()
    }

    pub fn has_broken(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item.state, State::Broken(_)))
    }

    /// Shows only the files that someone has to do something about.
    pub fn draw_problems(&mut self, ui: &mut egui::Ui, tool: Tool) {
        ui.spacing_mut().item_spacing.y = GAP;
        let mut change = None;
        let count = self.items.len();
        for (index, item) in self.items.iter_mut().enumerate() {
            if matches!(item.state, State::Locked { .. } | State::Broken(_)) {
                let size = vec2(ui.available_width(), ROW);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                draw_row(ui, rect, item, tool, index, count, false, &mut change);
            }
        }
        self.apply(ui, change);
    }

    pub fn draw(&mut self, ui: &mut egui::Ui, tool: Tool) {
        ui.spacing_mut().item_spacing.y = GAP;
        let top = ui.cursor().top();
        let count = self.items.len();
        let mut change = None;
        let mut dragged = None;
        for (index, item) in self.items.iter_mut().enumerate() {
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
        self.apply(ui, change);
    }

    fn apply(&mut self, ui: &egui::Ui, change: Option<Change>) {
        match change {
            Some(Change::Move(from, to)) => {
                let item = self.items.remove(from);
                self.items.insert(to, item);
            }
            Some(Change::Remove(index)) => {
                self.items.remove(index);
            }
            Some(Change::Try(index)) => self.read(&ui.ctx().clone(), index, true),
            None => {}
        }
    }
}

impl Item {
    pub fn has_password(&self) -> bool {
        !self.password.is_empty()
    }
}

enum Change {
    Move(usize, usize),
    Remove(usize),
    /// Try the password that was typed.
    Try(usize),
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    ui: &mut egui::Ui,
    rect: Rect,
    item: &mut Item,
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
    thumbnail(ui, place, item.kind, preview);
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

    let locked = matches!(item.state, State::Locked { .. });
    if locked {
        buttons.add_space(6.0);
        let mut try_it = theme::button(&mut buttons, "Unlock").clicked();
        buttons.add_space(6.0);
        let field = egui::TextEdit::singleline(&mut item.typed)
            .password(true)
            .hint_text("Password")
            .margin(egui::Margin::symmetric(10, 7))
            .desired_width(110.0);
        let response = buttons.add(field);
        let label = format!("Password of {name}");
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::PasswordInput, true, &label));
        try_it |= response.lost_focus() && buttons.input(|i| i.key_pressed(egui::Key::Enter));
        if try_it && !item.typed.is_empty() {
            *change = Some(Change::Try(index));
        }
    }

    let right = buttons.min_rect().left() - 10.0;
    let about = match &item.state {
        State::Waiting | State::Reading => "Reading...".to_owned(),
        State::Ready { about, .. } if item.password.is_empty() => {
            format!("{about}, {}", size_label(item.size))
        }
        State::Ready { about, .. } => format!("{about}, {}, unlocked", size_label(item.size)),
        State::Locked { tried: false } => "Locked with a password".to_owned(),
        State::Locked { tried: true } => "This password does not fit".to_owned(),
        State::Broken(error) => error.clone(),
    };
    let color = if broken || matches!(item.state, State::Locked { tried: true }) {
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

/// Replaces folders by the files that are directly inside, as far as QuickConvert knows them.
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

/// Finds out what to show about a file: "12 pages" or "4000 x 3000", and a preview. With paper,
/// the file stays open to show its pages, and images are put on a page of their own.
fn inspect(path: &Path, kind: Kind, passwords: &[String], paper: Option<Paper>) -> Result<Found> {
    let mut open = None;
    let (about, preview, password) = match kind {
        Kind::Pdf => {
            let (pages, password) = Pages::open_with_any(path, passwords)?;
            let count = pages.count();
            let about = if count == 1 {
                "1 page".to_owned()
            } else {
                format!("{count} pages")
            };
            let preview = pages.draw_small(0, PREVIEW as f32)?.into();
            open = paper.map(|_| Arc::new(pages));
            (about, preview, password)
        }
        Kind::Image => {
            let bytes = images::read(path)?;
            if let Some(paper) = paper {
                let page = pdf::from_picture(&bytes, paper)?;
                let (pages, _) = Pages::read_with_any(page, &[String::new()])?;
                open = Some(Arc::new(pages));
            }
            let picture = images::decode(&bytes)?;
            let orientation = picture.orientation;
            let side = PREVIEW.min(picture.image.width().max(picture.image.height()));
            let mut small = picture.image.thumbnail(side, side);
            let (mut width, mut height) = (picture.image.width(), picture.image.height());
            small.apply_orientation(orientation);
            if (small.width() > small.height()) != (width > height) {
                (width, height) = (height, width);
            }
            let about = format!("{width} x {height} pixels");
            (about, small, String::new())
        }
    };
    let preview = to_egui(&preview);
    Ok(Found {
        about,
        preview,
        password,
        pages: open,
    })
}

pub fn to_egui(image: &DynamicImage) -> ColorImage {
    let size = [image.width() as usize, image.height() as usize];
    ColorImage::from_rgba_unmultiplied(size, image.to_rgba8().as_raw())
}
