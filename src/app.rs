//! The window: choosing a tool, choosing files and settings, waiting, and the result.

use crate::compress::Level;
use crate::drawings::{self, scene};
use crate::files::{List, inside_folders, line};
use crate::images::Format;
use crate::job::{Outcome, Running, Task};
use crate::output::{file_name, size_label};
use crate::pdf::Paper;
use crate::picker::Picker;
use crate::theme::{self, bold, regular};
use crate::tool::{Kind, Tool};
use eframe::egui::{
    self, Align, Align2, Frame, Key, Layout, Margin, Modifiers, Rect, Role, Sense, Stroke,
    StrokeKind, UiBuilder, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const SIDE: f32 = 310.0;

enum Message {
    Files(Option<Vec<PathBuf>>),
    Folder(Option<PathBuf>),
}

enum Stage {
    Files,
    Working(Running),
    Done(Outcome),
}

struct Settings {
    every_page: bool,
    level: Level,
    page_format: Format,
    dpi: u32,
    paper: Paper,
    border: bool,
    format: Format,
}

pub struct ConvertDesk {
    ctx: egui::Context,
    /// `None` on the first screen.
    tool: Option<Tool>,
    /// Files that were dropped on the first screen, before choosing a tool.
    waiting: Vec<PathBuf>,
    list: List,
    picker: Option<Picker>,
    settings: Settings,
    /// Where to save, if not next to the original.
    folder: Option<PathBuf>,
    stage: Stage,
    /// Files that were left out.
    note: Option<String>,
    error: Option<String>,
    dialog_open: bool,
    messages: (Sender<Message>, Receiver<Message>),
}

impl ConvertDesk {
    pub fn new(ctx: &egui::Context) -> ConvertDesk {
        theme::apply(ctx);
        ConvertDesk {
            ctx: ctx.clone(),
            tool: None,
            waiting: Vec::new(),
            list: List::default(),
            picker: None,
            settings: Settings {
                every_page: false,
                level: Level::Balanced,
                page_format: Format::Jpg,
                dpi: 150,
                paper: Paper::A4,
                border: false,
                format: Format::Jpg,
            },
            folder: None,
            stage: Stage::Files,
            note: None,
            error: None,
            dialog_open: false,
            messages: channel(),
        }
    }

    pub fn open(&mut self, tool: Tool) {
        self.clear();
        self.tool = Some(tool);
        let waiting = std::mem::take(&mut self.waiting);
        self.add(waiting);
    }

    /// Adds files, as if they were dropped into the window.
    pub fn add(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() || matches!(self.stage, Stage::Working(_)) {
            return;
        }
        let Some(tool) = self.tool else {
            self.waiting = inside_folders(paths);
            self.waiting.retain(|path| Kind::of(path).is_some());
            self.note = self
                .waiting
                .is_empty()
                .then(|| "ConvertDesk works with PDFs and images.".to_owned());
            return;
        };
        if matches!(self.stage, Stage::Done(_)) {
            self.clear();
        }
        self.error = None;
        self.note = self.list.add(&self.ctx, tool, paths);
        if tool == Tool::Split {
            self.picker = self
                .list
                .items
                .first()
                .map(|item| Picker::open(&self.ctx, item.path.clone()));
        }
    }

    /// Whether nothing is happening in the background.
    pub fn is_idle(&self) -> bool {
        !self.list.is_reading()
            && !matches!(self.stage, Stage::Working(_))
            && self
                .picker
                .as_ref()
                .is_none_or(|p| !p.is_drawing() && p.count() > 0 || self.list.has_broken())
    }

    pub fn list(&self) -> &List {
        &self.list
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        match &self.stage {
            Stage::Done(outcome) => Some(outcome),
            _ => None,
        }
    }

    pub fn save_in(&mut self, folder: PathBuf) {
        self.folder = Some(folder);
    }

    fn clear(&mut self) {
        self.list = List::default();
        self.picker = None;
        self.stage = Stage::Files;
        self.note = None;
        self.error = None;
    }

    /// Back to the first screen. Files that were not used yet come along.
    fn go_back(&mut self) {
        let unused = if matches!(self.stage, Stage::Files) {
            self.list.paths()
        } else {
            Vec::new()
        };
        self.clear();
        self.tool = None;
        self.waiting = unused;
    }

    fn pick_files(&mut self) {
        let Some(tool) = self.tool else { return };
        if std::mem::replace(&mut self.dialog_open, true) {
            return;
        }
        let (tx, ctx) = (self.messages.0.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let name = match tool.takes() {
                Kind::Pdf => "PDF",
                Kind::Image => "Images",
            };
            let dialog = rfd::FileDialog::new().add_filter(name, tool.takes().types());
            let files = if tool.takes_many() {
                dialog.pick_files()
            } else {
                dialog.pick_file().map(|file| vec![file])
            };
            let _ = tx.send(Message::Files(files));
            ctx.request_repaint();
        });
    }

    fn pick_folder(&mut self) {
        if std::mem::replace(&mut self.dialog_open, true) {
            return;
        }
        let (tx, ctx, start) = (self.messages.0.clone(), self.ctx.clone(), self.target());
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new();
            if let Some(start) = start {
                dialog = dialog.set_directory(start);
            }
            let _ = tx.send(Message::Folder(dialog.pick_folder()));
            ctx.request_repaint();
        });
    }

    fn target(&self) -> Option<PathBuf> {
        let next_to_file = || Some(self.list.items.first()?.path.parent()?.to_owned());
        self.folder.clone().or_else(next_to_file)
    }

    fn task(&self, tool: Tool) -> Task {
        let s = &self.settings;
        match tool {
            Tool::Merge => Task::Merge,
            Tool::Split if s.every_page => Task::EveryPage,
            Tool::Split => {
                Task::TakePages(self.picker.as_ref().map(Picker::chosen).unwrap_or_default())
            }
            Tool::Compress => Task::Compress(s.level),
            Tool::PdfToImages => Task::PdfToImages(s.page_format, s.dpi),
            Tool::ImagesToPdf => Task::ImagesToPdf(s.paper, s.border),
            Tool::ConvertImages => Task::ConvertImages(s.format),
        }
    }

    fn start(&mut self, tool: Tool) {
        let Some(folder) = self.target() else { return };
        self.error = None;
        self.note = None;
        let ctx = self.ctx.clone();
        let done = move || ctx.request_repaint();
        self.stage = Stage::Working(Running::start(
            self.task(tool),
            self.list.paths(),
            folder,
            done,
        ));
    }

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        self.update(ui);
        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::DESK))
            .show(ui, |ui| match (self.tool, &self.stage) {
                (None, _) => self.first_screen(ui),
                (Some(tool), Stage::Files) if self.list.items.is_empty() => {
                    self.empty_screen(ui, tool)
                }
                (Some(tool), Stage::Files) => self.files_screen(ui, tool),
                (Some(tool), Stage::Working(_)) => self.working_screen(ui, tool),
                (Some(tool), Stage::Done(_)) => self.done_screen(ui, tool),
            });
        let working = matches!(self.stage, Stage::Working(_));
        if !working && ui.input(|i| !i.raw.hovered_files.is_empty()) {
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop"));
            let painter = ui.ctx().layer_painter(layer);
            let area = ui.max_rect();
            painter.rect_filled(area, 0, theme::CARBON_WASH.gamma_multiply(0.94));
            drawings::drop_frame(&painter, area.shrink(14.0), theme::CARBON);
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                "Drop to add",
                bold(28.0),
                theme::CARBON,
            );
        }
    }

    fn update(&mut self, ui: &egui::Ui) {
        self.list.update(&self.ctx);
        if let Some(picker) = &mut self.picker {
            picker.update(&self.ctx);
        }
        while let Ok(message) = self.messages.1.try_recv() {
            self.dialog_open = false;
            match message {
                Message::Files(files) => self.add(files.unwrap_or_default()),
                Message::Folder(Some(folder)) => self.folder = Some(folder),
                Message::Folder(None) => {}
            }
        }
        if let Stage::Working(running) = &self.stage {
            if let Some(result) = running.result() {
                let cancelled = running.progress.is_cancelled();
                self.stage = Stage::Files;
                match result {
                    Ok(outcome) => self.stage = Stage::Done(outcome),
                    Err(_) if cancelled => {
                        self.note = Some("Cancelled. Nothing was saved.".to_owned())
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            self.ctx.request_repaint_after(Duration::from_millis(60));
            return;
        }
        let dropped: Vec<PathBuf> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        self.add(dropped);
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::O)) {
            self.pick_files();
        }
        let typing = ui.ctx().text_edit_focused();
        if !typing
            && self.tool.is_some()
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.go_back();
        }
    }

    fn first_screen(&mut self, ui: &mut egui::Ui) {
        let area = ui.max_rect();
        let width = (area.width() - 72.0).min(1080.0);
        let left = area.center().x - width / 2.0;
        let bar = Rect::from_min_size(pos2(left, area.top() + 30.0), vec2(width, 44.0));
        let mut header = ui.new_child(
            UiBuilder::new()
                .max_rect(bar)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let title = match self.waiting.len() {
            0 => "What do you want to do?".to_owned(),
            _ => format!("{} ready. Now pick a tool.", self.waiting_label()),
        };
        header.label(egui::RichText::new(title).font(bold(27.0)));
        if !self.waiting.is_empty() {
            header.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::button(ui, "Forget these files").clicked() {
                    self.waiting.clear();
                }
            });
        }

        const GAP: f32 = 16.0;
        let top = bar.bottom() + 20.0;
        let footer = area.bottom() - 46.0;
        let card = vec2(
            (width - 2.0 * GAP) / 3.0,
            ((footer - top - GAP) / 2.0 - 6.0).clamp(210.0, 270.0),
        );
        for (i, tool) in Tool::ALL.into_iter().enumerate() {
            let (column, row) = ((i % 3) as f32, (i / 3) as f32);
            let corner = pos2(left + column * (card.x + GAP), top + row * (card.y + GAP));
            let usable = self.waiting.is_empty()
                || self
                    .waiting
                    .iter()
                    .any(|path| Kind::of(path) == Some(tool.takes()));
            ui.add_enabled_ui(usable, |ui| {
                if draw_card(ui, Rect::from_min_size(corner, card), tool).clicked() {
                    self.open(tool);
                }
            });
        }
        let (text, color) = match &self.note {
            Some(note) => (note.clone(), theme::ALERT),
            None => (
                format!(
                    "{}  Everything happens on this computer. Your files are never uploaded.",
                    icon::LOCK_SIMPLE
                ),
                theme::INK_SOFT,
            ),
        };
        let place = pos2(left, footer + 16.0);
        line(ui, place, width, &text, regular(14.0), color);
    }

    /// "2 PDFs and 1 image"
    fn waiting_label(&self) -> String {
        let count = |kind: Kind| {
            self.waiting
                .iter()
                .filter(|p| Kind::of(p) == Some(kind))
                .count()
        };
        let parts: Vec<String> = [Kind::Pdf, Kind::Image]
            .into_iter()
            .filter(|&kind| count(kind) > 0)
            .map(|kind| kind.count(count(kind)))
            .collect();
        parts.join(" and ")
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, tool: Tool) {
        let frame = Frame::new()
            .fill(theme::SHEET)
            .inner_margin(Margin::symmetric(16, 11));
        egui::Panel::top("top").frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                if theme::button(ui, &format!("{}  All tools", icon::ARROW_LEFT)).clicked() {
                    self.go_back();
                }
                ui.add_space(8.0);
                ui.heading(tool.name());
            });
        });
    }

    fn empty_screen(&mut self, ui: &mut egui::Ui, tool: Tool) {
        self.top_bar(ui, tool);
        egui::CentralPanel::default()
            .frame(Frame::new().inner_margin(Margin::same(28)))
            .show(ui, |ui| {
                let area = ui.max_rect();
                drawings::drop_frame(ui.painter(), area, theme::INK_SOFT);
                scene(ui.painter(), tool, area.center() - vec2(0.0, 118.0), 1.0);
                let middle = Rect::from_center_size(
                    area.center() + vec2(0.0, 70.0),
                    vec2(area.width() - 60.0, 230.0),
                );
                let mut ui = ui.new_child(
                    UiBuilder::new()
                        .max_rect(middle)
                        .layout(Layout::top_down(Align::Center)),
                );
                let (title, action) = match (tool.takes(), tool.takes_many()) {
                    (Kind::Pdf, true) => ("Drop your PDFs here", "Choose PDFs"),
                    (Kind::Pdf, false) => ("Drop your PDF here", "Choose a PDF"),
                    (Kind::Image, _) => ("Drop your images here", "Choose images"),
                };
                ui.label(egui::RichText::new(title).font(bold(23.0)));
                ui.label(theme::soft(tool.about()));
                ui.add_space(12.0);
                if theme::primary_button(&mut ui, action, vec2(200.0, 46.0)).clicked() {
                    self.pick_files();
                }
                if let Some(note) = &self.note {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(note).color(theme::ALERT));
                }
            });
    }

    fn files_screen(&mut self, ui: &mut egui::Ui, tool: Tool) {
        self.top_bar(ui, tool);
        let frame = Frame::new()
            .fill(theme::SHEET)
            .inner_margin(Margin::same(18));
        egui::Panel::right("side")
            .exact_size(SIDE)
            .resizable(false)
            .frame(frame)
            .show(ui, |ui| {
                egui::Panel::bottom("start")
                    .frame(Frame::new())
                    .show_separator_line(false)
                    .show(ui, |ui| self.start_area(ui, tool));
                egui::CentralPanel::default()
                    .frame(Frame::new())
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| self.options(ui, tool));
                    });
            });
        egui::CentralPanel::default()
            .frame(Frame::new().inner_margin(Margin::same(18)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let text = match (tool, self.list.items.as_slice()) {
                        (Tool::Split, [file]) => file_name(&file.path),
                        (_, items) => tool.takes().count(items.len()),
                    };
                    let more = match (tool.takes(), tool.takes_many()) {
                        (_, false) => "Choose another PDF",
                        (Kind::Pdf, _) => "Add PDFs",
                        (Kind::Image, _) => "Add images",
                    };
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if theme::button(ui, &format!("{}  {more}", icon::PLUS)).clicked() {
                            self.pick_files();
                        }
                        if tool.takes_many() && theme::button(ui, "Remove all").clicked() {
                            self.clear();
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let text = egui::RichText::new(text).font(bold(18.0));
                            ui.add(egui::Label::new(text).truncate());
                        });
                    });
                });
                if let Some(note) = &self.note {
                    ui.label(theme::soft(note.as_str()));
                }
                if let Some(error) = &self.error {
                    theme::alert(ui, error);
                }
                ui.add_space(4.0);
                match &mut self.picker {
                    Some(picker) if !self.list.has_broken() => {
                        picker.draw(ui, !self.settings.every_page)
                    }
                    _ => {
                        egui::ScrollArea::vertical()
                            .auto_shrink(false)
                            .show(ui, |ui| self.list.draw(ui, tool));
                    }
                }
            });
    }

    fn options(&mut self, ui: &mut egui::Ui, tool: Tool) {
        /// Shows one option, and takes it over when it is clicked.
        fn pick<T: PartialEq>(ui: &mut egui::Ui, value: &mut T, this: T, title: &str, about: &str) {
            if theme::choice(ui, *value == this, title, about).clicked() {
                *value = this;
            }
        }
        let s = &mut self.settings;
        match tool {
            Tool::Merge => {
                ui.label(theme::strong("Order"));
                ui.label(theme::soft(
                    "The PDFs are joined from top to bottom. Drag them to change the order.",
                ));
                ui.add_space(4.0);
                ui.label(theme::soft(
                    "Each file gets a bookmark, so it is easy to find again.",
                ));
            }
            Tool::Split => {
                pick(
                    ui,
                    &mut s.every_page,
                    false,
                    "Pick pages",
                    "Makes one PDF with the pages you click.",
                );
                pick(
                    ui,
                    &mut s.every_page,
                    true,
                    "Every page",
                    "Makes a new folder with one PDF for each page.",
                );
                if let Some(picker) = &mut self.picker
                    && !s.every_page
                {
                    ui.add_space(8.0);
                    picker.draw_field(ui);
                }
            }
            Tool::Compress => {
                ui.label(theme::strong("How small?"));
                let level = &mut s.level;
                pick(
                    ui,
                    level,
                    Level::Light,
                    "A bit smaller",
                    "Images stay sharp enough for printing.",
                );
                pick(
                    ui,
                    level,
                    Level::Balanced,
                    "Smaller",
                    "Good for screens and email.",
                );
                pick(
                    ui,
                    level,
                    Level::Strong,
                    "As small as possible",
                    "Images get blurry when you zoom in.",
                );
                ui.add_space(4.0);
                ui.label(theme::soft(
                    "Text always stays sharp. PDFs with many images shrink the most.",
                ));
            }
            Tool::PdfToImages => {
                ui.label(theme::strong("Format"));
                pick(
                    ui,
                    &mut s.page_format,
                    Format::Jpg,
                    "JPG",
                    "Small files that open everywhere.",
                );
                pick(
                    ui,
                    &mut s.page_format,
                    Format::Png,
                    "PNG",
                    "Sharper text, but bigger files.",
                );
                ui.add_space(8.0);
                ui.label(theme::strong("Detail"));
                pick(
                    ui,
                    &mut s.dpi,
                    150,
                    "Normal",
                    "For screens. 150 pixels per inch.",
                );
                pick(
                    ui,
                    &mut s.dpi,
                    300,
                    "High",
                    "For printing. 300 pixels per inch.",
                );
            }
            Tool::ImagesToPdf => {
                ui.label(theme::strong("Page size"));
                pick(
                    ui,
                    &mut s.paper,
                    Paper::A4,
                    "A4",
                    "210 x 297 mm, turned to fit each image.",
                );
                pick(
                    ui,
                    &mut s.paper,
                    Paper::Letter,
                    "US Letter",
                    "8.5 x 11 inches, turned to fit each image.",
                );
                pick(
                    ui,
                    &mut s.paper,
                    Paper::Picture,
                    "Same as image",
                    "No empty space around the images.",
                );
                ui.add_space(8.0);
                ui.checkbox(&mut s.border, "White border");
            }
            Tool::ConvertImages => {
                ui.label(theme::strong("Convert to"));
                pick(
                    ui,
                    &mut s.format,
                    Format::Jpg,
                    "JPG",
                    "Small files. Best for photos.",
                );
                pick(
                    ui,
                    &mut s.format,
                    Format::Png,
                    "PNG",
                    "Keeps every detail. Best for screenshots, drawings and transparent images.",
                );
            }
        }
    }

    /// Where to save, and the big button.
    fn start_area(&mut self, ui: &mut egui::Ui, tool: Tool) {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let folder = self.target().unwrap_or_default();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::button(ui, "Change")
                    .on_hover_text("Save somewhere else")
                    .clicked()
                {
                    self.pick_folder();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(theme::soft("Save in").size(13.0));
                        let full = folder.display().to_string();
                        ui.add(egui::Label::new(theme::strong(file_name(&folder))).truncate())
                            .on_hover_text(full);
                    });
                });
            });
        });
        ui.add_space(6.0);
        let count = self.list.items.len();
        let picked = self.picker.as_ref().map_or(0, |p| p.chosen().len());
        let pages = self.picker.as_ref().map_or(0, Picker::count);
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let text = match tool {
            Tool::Merge => format!("Merge {count} PDF{}", plural(count)),
            Tool::Split if self.settings.every_page => format!("Save {pages} PDF{}", plural(pages)),
            Tool::Split if picked == 0 => "Save pages".to_owned(),
            Tool::Split => format!("Save {picked} page{}", plural(picked)),
            Tool::Compress => format!("Compress {count} PDF{}", plural(count)),
            Tool::PdfToImages => "Save as images".to_owned(),
            Tool::ImagesToPdf => "Make a PDF".to_owned(),
            Tool::ConvertImages => format!("Convert {count} image{}", plural(count)),
        };
        // Pages from before the mistake are still marked.
        let typo = self.picker.as_ref().is_some_and(|p| p.error.is_some());
        let missing = if self.list.has_broken() {
            Some("Remove the file marked in red first.")
        } else if tool == Tool::Merge && count < 2 {
            Some("Add at least one more PDF.")
        } else if tool == Tool::Split && !self.settings.every_page && typo {
            Some("Check the page numbers.")
        } else if tool == Tool::Split && !self.settings.every_page && picked == 0 {
            Some("Click the pages you want to keep.")
        } else {
            None
        };
        // The line is always there, so that nothing jumps when it is needed.
        ui.label(theme::soft(missing.unwrap_or(" ")).size(13.5));
        let ready =
            missing.is_none() && !self.list.is_reading() && (tool != Tool::Split || pages > 0);
        let size = vec2(ui.available_width(), 48.0);
        if ui
            .add_enabled_ui(ready, |ui| theme::primary_button(ui, &text, size))
            .inner
            .clicked()
        {
            self.start(tool);
        }
    }

    fn working_screen(&mut self, ui: &mut egui::Ui, tool: Tool) {
        let Stage::Working(running) = &self.stage else {
            return;
        };
        let mut ui = middle(ui, 420.0, 230.0);
        let (rect, _) = ui.allocate_exact_size(vec2(230.0, 100.0), Sense::hover());
        scene(ui.painter(), tool, rect.center(), 1.0);
        ui.add_space(10.0);
        let cancelled = running.progress.is_cancelled();
        let text = if cancelled {
            "Stopping..."
        } else {
            "Working on it..."
        };
        ui.label(egui::RichText::new(text).font(bold(21.0)));
        let bar = egui::ProgressBar::new(running.progress.fraction())
            .desired_height(10.0)
            .fill(theme::CARBON);
        ui.add(bar);
        ui.add_space(6.0);
        if ui
            .add_enabled_ui(!cancelled, |ui| theme::button(ui, "Cancel"))
            .inner
            .clicked()
        {
            running.progress.cancel();
        }
    }

    fn done_screen(&mut self, ui: &mut egui::Ui, tool: Tool) {
        let Stage::Done(outcome) = &self.stage else {
            return;
        };
        let files = outcome.files.clone();
        let shown = files.len().min(4);
        let extra = shown
            + usize::from(files.len() > shown)
            + outcome.notes.len()
            + usize::from(outcome.sizes.is_some());
        let mut ui = middle(ui, 560.0, 230.0 + extra as f32 * 28.0);
        let (rect, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
        let color = if files.is_empty() {
            theme::INK_SOFT
        } else {
            theme::GOOD
        };
        drawings::check(ui.painter(), rect.center(), 30.0, color);
        ui.add_space(4.0);
        let title = match files.as_slice() {
            [] => "Nothing to change".to_owned(),
            [file] => format!("Saved in {}", folder_name(file)),
            [file, ..] => format!("{} files saved in {}", files.len(), folder_name(file)),
        };
        ui.add(egui::Label::new(egui::RichText::new(title).font(bold(23.0))).truncate());
        for file in &files[..shown] {
            ui.add(egui::Label::new(file_name(file)).truncate())
                .on_hover_text(file.display().to_string());
        }
        if files.len() > shown {
            ui.label(theme::soft(format!("and {} more", files.len() - shown)));
        }
        if let Some((before, after)) = outcome.sizes {
            let saved = 100.0 - after as f64 / before.max(1) as f64 * 100.0;
            let text = format!(
                "{} is now {}, {saved:.0}% smaller",
                size_label(before),
                size_label(after)
            );
            ui.label(
                egui::RichText::new(text)
                    .font(bold(15.0))
                    .color(theme::GOOD),
            );
        }
        for note in &outcome.notes {
            ui.add(egui::Label::new(theme::soft(note.as_str())).truncate());
        }
        ui.add_space(12.0);
        if let Some(first) = files.first() {
            let (main, other) = (vec2(170.0, 46.0), vec2(150.0, 46.0));
            ui.allocate_ui_with_layout(
                vec2(main.x + other.x + 8.0, 46.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let open = if files.len() == 1 {
                        "Open file"
                    } else {
                        "Open first file"
                    };
                    let result = if theme::primary_button(ui, "Show in folder", main).clicked() {
                        opener::reveal(first)
                    } else if ui.add(egui::Button::new(open).min_size(other)).clicked() {
                        opener::open(first)
                    } else {
                        Ok(())
                    };
                    if let Err(error) = result {
                        self.error = Some(format!("Windows could not open it: {error}"));
                    }
                },
            );
        }
        if let Some(error) = &self.error {
            ui.label(egui::RichText::new(error).color(theme::ALERT));
        }
        ui.add_space(4.0);
        ui.allocate_ui_with_layout(
            vec2(328.0, 34.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                let size = vec2(160.0, 34.0);
                let again = ui.add(egui::Button::new("Do more files").min_size(size));
                if again.on_hover_text(tool.name()).clicked() {
                    self.clear();
                }
                if ui
                    .add(egui::Button::new("All tools").min_size(size))
                    .clicked()
                {
                    self.go_back();
                }
            },
        );
    }
}

fn folder_name(file: &std::path::Path) -> String {
    file.parent().map(file_name).unwrap_or_default()
}

/// An area in the middle of the window, for things that are centered.
fn middle(ui: &mut egui::Ui, width: f32, height: f32) -> egui::Ui {
    let rect = Rect::from_center_size(ui.max_rect().center(), vec2(width, height));
    ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::Center)),
    )
}

fn draw_card(ui: &mut egui::Ui, rect: Rect, tool: Tool) -> egui::Response {
    let enabled = ui.is_enabled();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.scope_id().with(tool.name()), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, tool.name()));
    let hovered = response.hovered() && enabled;
    let stroke = if hovered {
        Stroke::new(2.0, theme::CARBON)
    } else {
        Stroke::new(1.0, theme::LINE)
    };
    let painter = ui.painter();
    let fill = if response.is_pointer_button_down_on() {
        theme::CARBON_WASH
    } else {
        theme::SHEET
    };
    painter.rect(rect, 10, fill, stroke, StrokeKind::Inside);

    let text = rect.shrink(20.0);
    let about = painter.layout(
        tool.about().to_owned(),
        regular(14.0),
        theme::INK_SOFT,
        text.width(),
    );
    // Two lines for every card, so that all names are at the same height.
    let name = pos2(text.left(), text.bottom() - 40.0 - 27.0);
    painter.text(name, Align2::LEFT_TOP, tool.name(), bold(18.0), theme::INK);
    painter.galley(name + vec2(0.0, 28.0), about, theme::INK_SOFT);
    let picture = pos2(rect.center().x, (rect.top() + name.y) / 2.0 + 2.0);
    scene(painter, tool, picture, if enabled { 1.0 } else { 0.7 });
    theme::focus_ring(ui, &response);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

impl eframe::App for ConvertDesk {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }

    fn on_exit(&mut self) {
        // Stops a running job and removes its unfinished files.
        if let Stage::Working(running) = std::mem::replace(&mut self.stage, Stage::Files) {
            running.stop();
        }
    }
}
