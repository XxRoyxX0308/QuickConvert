//! The window: choosing a tool, choosing files and settings, waiting, and the result.

use crate::compress::Level;
use crate::drawings::{self, scene};
use crate::editor::{Desk, Editor};
use crate::files::{List, inside_folders, line};
use crate::images::Format;
use crate::job::{Outcome, Running, Task};
use crate::output::{file_name, size_label};
use crate::pdf::Paper;
use crate::splitter::Splitter;
use crate::theme::{self, bold, regular};
use crate::tool::{Kind, Tool, count_files};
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
    /// A picture to put on a page.
    Photo(Option<PathBuf>),
    Folder(Option<PathBuf>),
}

enum Stage {
    Files,
    Working(Running),
    Done(Outcome),
}

/// What someone wants to do, although changes are not saved yet.
#[derive(Clone, Copy)]
enum Leaving {
    Back,
    Close,
}

struct Settings {
    level: Level,
    page_format: Format,
    dpi: u32,
    paper: Paper,
    border: bool,
    format: Format,
}

pub struct QuickConvert {
    ctx: egui::Context,
    /// `None` on the first screen.
    tool: Option<Tool>,
    /// Files that were dropped on the first screen, before choosing a tool.
    waiting: Vec<PathBuf>,
    list: List,
    /// The pages of the files, if the tool shows them.
    editor: Editor,
    splitter: Splitter,
    settings: Settings,
    /// Where to save, if not next to the original.
    folder: Option<PathBuf>,
    stage: Stage,
    /// Files that were left out.
    note: Option<String>,
    error: Option<String>,
    dialog_open: bool,
    /// Whether a text field or a list was open until now. Then Escape only leaves that.
    was_typing: bool,
    /// Asks whether to go, because changes would be lost.
    leaving: Option<Leaving>,
    messages: (Sender<Message>, Receiver<Message>),
}

impl QuickConvert {
    pub fn new(ctx: &egui::Context) -> QuickConvert {
        theme::apply(ctx);
        QuickConvert {
            ctx: ctx.clone(),
            tool: None,
            waiting: Vec::new(),
            list: List::default(),
            editor: Editor::default(),
            splitter: Splitter::default(),
            settings: Settings {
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
            was_typing: false,
            leaving: None,
            messages: channel(),
        }
    }

    pub fn open(&mut self, tool: Tool) {
        self.clear();
        self.tool = Some(tool);
        let waiting = std::mem::take(&mut self.waiting);
        self.add(waiting);
    }

    /// Takes files that were dropped into the window.
    pub fn drop_files(&mut self, paths: Vec<PathBuf>) {
        let is_editing = self.tool == Some(Tool::Edit) && matches!(self.stage, Stage::Files);
        if is_editing && self.editor.takes_photos(&paths) {
            for path in paths {
                self.editor.canvas.place_photo(&self.ctx, path);
            }
        } else {
            self.add(paths);
        }
    }

    /// Adds files to the list.
    fn add(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() || matches!(self.stage, Stage::Working(_)) {
            return;
        }
        let Some(tool) = self.tool else {
            self.waiting = inside_folders(paths);
            self.waiting.retain(|path| Kind::of(path).is_some());
            self.note = self
                .waiting
                .is_empty()
                .then(|| "QuickConvert works with PDFs and images.".to_owned());
            return;
        };
        if matches!(self.stage, Stage::Done(_)) {
            self.clear();
        }
        self.error = None;
        self.note = self.list.add(&self.ctx, tool, paths);
    }

    /// Whether nothing is happening in the background.
    pub fn is_idle(&self) -> bool {
        !self.list.is_reading()
            && !matches!(self.stage, Stage::Working(_))
            && !self.editor.is_busy()
            && !self.splitter.is_busy()
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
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
        self.list.clear();
        self.editor = Editor::default();
        self.splitter = Splitter::default();
        self.stage = Stage::Files;
        self.note = None;
        self.error = None;
    }

    /// Whether there are changes that would be lost now.
    fn is_unsaved(&self) -> bool {
        self.tool == Some(Tool::Edit) && self.editor.is_unsaved
    }

    /// Back to the first screen, unless something would be lost.
    fn ask_to_go_back(&mut self) {
        if self.is_unsaved() {
            self.leaving = Some(Leaving::Back);
        } else {
            self.go_back();
        }
    }

    /// Back to the first screen. Files that were not used yet come along.
    fn go_back(&mut self) {
        let unused = if matches!(self.stage, Stage::Files) {
            self.list.paths().map(PathBuf::from).collect()
        } else {
            Vec::new()
        };
        self.clear();
        self.tool = None;
        self.waiting = unused;
    }

    fn pick_files(&mut self) {
        if std::mem::replace(&mut self.dialog_open, true) {
            return;
        }
        let kinds = self.tool.map_or(&[Kind::Pdf, Kind::Image][..], Tool::takes);
        let many = self.tool.is_none_or(Tool::takes_many);
        let (tx, ctx) = (self.messages.0.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let name = match kinds {
                [Kind::Pdf] => "PDF",
                [Kind::Image] => "Images",
                _ => "PDFs and images",
            };
            let types: Vec<&str> = kinds
                .iter()
                .flat_map(|kind| kind.types())
                .copied()
                .collect();
            let dialog = rfd::FileDialog::new().add_filter(name, &types);
            let files = if many {
                dialog.pick_files()
            } else {
                dialog.pick_file().map(|file| vec![file])
            };
            let _ = tx.send(Message::Files(files));
            ctx.request_repaint();
        });
    }

    fn pick_photo(&mut self) {
        if std::mem::replace(&mut self.dialog_open, true) {
            return;
        }
        let (tx, ctx) = (self.messages.0.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new().add_filter("Images", Kind::Image.types());
            let _ = tx.send(Message::Photo(dialog.pick_file()));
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

    /// What the big button does, or what is still missing.
    fn task(&self, tool: Tool) -> Result<Task, &'static str> {
        if self.list.has_broken() {
            return Err("Remove the file marked in red first.");
        }
        if self.list.has_locked() {
            return Err("Type the password of the locked file.");
        }
        if self.list.is_reading() {
            return Err("Reading the files...");
        }
        let s = &self.settings;
        Ok(match tool {
            Tool::Edit => return self.editor.task(&self.list),
            Tool::Split => return self.splitter.task(),
            Tool::Merge if self.list.items.len() < 2 => return Err("Add at least one more file."),
            Tool::Merge => Task::Merge,
            Tool::Unlock => Task::Unlock,
            Tool::Compress => Task::Compress(s.level),
            Tool::PdfToImages => Task::PdfToImages(s.page_format, s.dpi),
            Tool::ImagesToPdf => Task::ImagesToPdf(s.paper, s.border),
            Tool::ConvertImages => Task::ConvertImages(s.format),
        })
    }

    fn start(&mut self, tool: Tool) {
        // Text that is still being typed has to be saved too.
        self.editor.finish_typing();
        let (Some(folder), Ok(task)) = (self.target(), self.task(tool)) else {
            return;
        };
        self.error = None;
        self.note = None;
        let ctx = self.ctx.clone();
        let done = move || ctx.request_repaint();
        self.stage = Stage::Working(Running::start(task, self.list.inputs(), folder, done));
    }

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        self.update(ui);
        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::DESK))
            .show(ui, |ui| {
                if self.leaving.is_some() {
                    ui.disable();
                }
                match (self.tool, &self.stage) {
                    (None, _) => self.first_screen(ui),
                    (Some(tool), Stage::Files) if self.list.items.is_empty() => {
                        self.empty_screen(ui, tool)
                    }
                    (Some(tool), Stage::Files) => self.files_screen(ui, tool),
                    (Some(tool), Stage::Working(_)) => self.working_screen(ui, tool),
                    (Some(tool), Stage::Done(_)) => self.done_screen(ui, tool),
                }
            });
        if let Some(leaving) = self.leaving {
            self.ask_about_changes(leaving);
        }
        self.was_typing = ui.ctx().text_edit_focused() || egui::Popup::is_any_open(ui.ctx());
        let working = matches!(self.stage, Stage::Working(_));
        let hovered: Vec<PathBuf> = ui.input(|i| {
            let files = i.raw.hovered_files.iter();
            files
                .map(|file| file.path.clone().unwrap_or_default())
                .collect()
        });
        if !working && !hovered.is_empty() {
            let on_page = self.tool == Some(Tool::Edit) && self.editor.takes_photos(&hovered);
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop"));
            let painter = ui.ctx().layer_painter(layer);
            let area = ui.max_rect();
            painter.rect_filled(area, 0, theme::CARBON_WASH.gamma_multiply(0.94));
            drawings::drop_frame(&painter, area.shrink(14.0), theme::CARBON);
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                if on_page {
                    "Drop to put it on this page"
                } else {
                    "Drop to add"
                },
                bold(28.0),
                theme::CARBON,
            );
        }
    }

    fn ask_about_changes(&mut self, leaving: Leaving) {
        let frame = Frame::popup(&self.ctx.global_style()).inner_margin(Margin::same(22));
        let modal = egui::Modal::new(egui::Id::unique("leaving")).frame(frame);
        let modal = modal.show(&self.ctx, |ui| {
            ui.set_width(360.0);
            ui.label(egui::RichText::new("Your changes are not saved").font(bold(19.0)));
            ui.label(theme::soft(
                "The original files stay as they are, but what you did here would be lost.",
            ));
            ui.add_space(8.0);
            let mut answer = None;
            ui.horizontal(|ui| {
                if theme::primary_button(ui, "Keep editing", vec2(150.0, 40.0)).clicked() {
                    answer = Some(false);
                }
                let leave = egui::Button::new("Leave without saving").min_size(vec2(180.0, 40.0));
                if ui.add(leave).clicked() {
                    answer = Some(true);
                }
            });
            answer
        });
        let answer = modal.inner.or(modal.should_close().then_some(false));
        let Some(leave) = answer else { return };
        self.leaving = None;
        match leaving {
            _ if !leave => {}
            Leaving::Back => self.go_back(),
            Leaving::Close => {
                self.editor.is_unsaved = false;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn update(&mut self, ui: &egui::Ui) {
        self.list.update(&self.ctx);
        match self.tool {
            Some(Tool::Edit) => self.editor.update(&self.ctx, &self.list),
            Some(Tool::Split) => self.splitter.update(&self.ctx, &self.list),
            _ => {}
        }
        if std::mem::take(&mut self.editor.canvas.wants_photo) {
            self.pick_photo();
        }
        if self.is_unsaved() && ui.input(|i| i.viewport().close_requested()) {
            self.leaving = Some(Leaving::Close);
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        while let Ok(message) = self.messages.1.try_recv() {
            self.dialog_open = false;
            match message {
                Message::Files(files) => self.add(files.unwrap_or_default()),
                Message::Photo(Some(path)) => self.editor.canvas.place_photo(&self.ctx, path),
                Message::Photo(None) => {}
                Message::Folder(Some(folder)) => self.folder = Some(folder),
                Message::Folder(None) => {}
            }
        }
        if let Stage::Working(running) = &self.stage {
            if let Some(result) = running.result() {
                let cancelled = running.progress.is_cancelled();
                self.stage = Stage::Files;
                match result {
                    Ok(outcome) => {
                        self.stage = Stage::Done(outcome);
                        self.editor.is_unsaved = false;
                    }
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
        if self.leaving.is_some() {
            return;
        }
        self.drop_files(dropped);
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::O)) {
            self.pick_files();
        }
    }

    /// Runs after everything else had a chance to use the key.
    fn leave_with_escape(&mut self, ui: &egui::Ui) {
        if self.leaving.is_none()
            && !self.was_typing
            && self.tool.is_some()
            && !matches!(self.stage, Stage::Working(_))
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.ask_to_go_back();
        }
    }

    fn first_screen(&mut self, ui: &mut egui::Ui) {
        const GAP: f32 = 14.0;
        let area = ui.max_rect();
        let width = (area.width() - 72.0).min(1240.0);
        let left = area.center().x - width / 2.0;
        let bar = Rect::from_min_size(pos2(left, area.top() + 24.0), vec2(width, 44.0));
        let mut header = ui.new_child(
            UiBuilder::new()
                .max_rect(bar)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let title = match self.waiting.len() {
            0 => "What do you want to do?".to_owned(),
            _ => {
                let files = count_files(self.waiting.iter().map(PathBuf::as_path));
                format!("{files} ready. What do you want to do?")
            }
        };
        header.label(egui::RichText::new(title).font(bold(27.0)));
        if !self.waiting.is_empty() {
            header.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::button(ui, "Forget these files").clicked() {
                    self.waiting.clear();
                }
            });
        }

        // The main tool on the left, everything else on the right.
        let top = bar.bottom() + 16.0;
        let footer = area.bottom() - 44.0;
        let height = (footer - top - 8.0).clamp(420.0, 640.0);
        let main = Rect::from_min_size(pos2(left, top), vec2(width * 0.42, height));
        if draw_main_card(ui, main).clicked() {
            self.open(Tool::Edit);
        }
        let side = main.right() + GAP + 6.0;
        let card = vec2(
            (left + width - side - GAP) / 2.0,
            (height - 3.0 * GAP) / 4.0,
        );
        let place = |i: usize| {
            let (column, row) = ((i % 2) as f32, (i / 2) as f32);
            let corner = pos2(side + column * (card.x + GAP), top + row * (card.y + GAP));
            Rect::from_min_size(corner, card)
        };
        let others = Tool::ALL.into_iter().filter(|&tool| tool != Tool::Edit);
        for (i, tool) in others.enumerate() {
            let usable =
                self.waiting.is_empty() || self.waiting.iter().any(|path| tool.accepts(path));
            ui.add_enabled_ui(usable, |ui| {
                if draw_card(ui, place(i), tool).clicked() {
                    self.open(tool);
                }
            });
        }
        if draw_drop_card(ui, place(Tool::ALL.len() - 1)).clicked() {
            self.pick_files();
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

    fn top_bar(&mut self, ui: &mut egui::Ui, tool: Tool) {
        let frame = Frame::new()
            .fill(theme::SHEET)
            .inner_margin(Margin::symmetric(16, 11));
        egui::Panel::top("top").frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                if theme::button(ui, &format!("{}  All tools", icon::ARROW_LEFT)).clicked() {
                    self.ask_to_go_back();
                }
                ui.add_space(8.0);
                ui.heading(tool.name());
                if tool == Tool::Edit && !self.list.items.is_empty() {
                    self.edit_bar(ui);
                }
            });
        });
    }

    /// The two ways to look at the pages, and what is always useful there.
    fn edit_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        // Files that wait for a password have no pages yet.
        if !self.editor.is_empty() {
            let before = self.editor.desk;
            let tabs = [
                (Desk::Pages, icon::SQUARES_FOUR, "Pages"),
                (Desk::Draw, icon::PENCIL_SIMPLE, "Draw and write"),
            ];
            theme::tabs(ui, &mut self.editor.desk, &tabs);
            if self.editor.desk != before {
                self.editor.finish_typing();
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let add = theme::button(ui, &format!("{}  Add files", icon::PLUS));
            if add
                .on_hover_text("Add the pages of more PDFs and images")
                .clicked()
            {
                self.pick_files();
            }
            ui.add_enabled_ui(self.editor.can_redo(), |ui| {
                if theme::icon_button(ui, icon::ARROW_U_UP_RIGHT, "Redo").clicked() {
                    self.editor.redo();
                }
            });
            ui.add_enabled_ui(self.editor.can_undo(), |ui| {
                if theme::icon_button(ui, icon::ARROW_U_UP_LEFT, "Undo").clicked() {
                    self.editor.undo();
                }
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
                let place = area.center() - vec2(0.0, 118.0);
                scene(ui.painter(), tool, place, 1.0, 1.0);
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
                    ([Kind::Pdf], true) => ("Drop your PDFs here", "Choose PDFs"),
                    ([Kind::Pdf], false) => ("Drop your PDF here", "Choose a PDF"),
                    ([Kind::Image], _) => ("Drop your images here", "Choose images"),
                    _ => ("Drop your PDFs and images here", "Choose files"),
                };
                ui.label(egui::RichText::new(title).font(bold(23.0)));
                ui.label(theme::soft(match tool {
                    Tool::Edit => "Put pages together, draw and write on them, and save them the way you need.",
                    _ => tool.about(),
                }));
                ui.add_space(12.0);
                if theme::primary_button(&mut ui, action, vec2(200.0, 46.0)).clicked() {
                    self.pick_files();
                }
                if let Some(note) = &self.note {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(note).color(theme::ALERT));
                }
            });
        self.leave_with_escape(ui);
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
                if tool == Tool::Edit {
                    self.edit_area(ui);
                    return;
                }
                ui.horizontal(|ui| {
                    let text = match (tool, self.list.items.as_slice()) {
                        (Tool::Split, [file]) => file_name(&file.path),
                        _ => count_files(self.list.paths()),
                    };
                    let more = match (tool.takes(), tool.takes_many()) {
                        (_, false) => "Choose another PDF",
                        ([Kind::Pdf], _) => "Add PDFs",
                        ([Kind::Image], _) => "Add images",
                        _ => "Add files",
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
                self.draw_notes(ui);
                ui.add_space(4.0);
                if tool == Tool::Split && self.list.is_ready() {
                    self.splitter.draw(ui);
                } else {
                    egui::ScrollArea::vertical()
                        .auto_shrink(false)
                        .show(ui, |ui| self.list.draw(ui, tool));
                }
            });
        self.leave_with_escape(ui);
    }

    fn draw_notes(&self, ui: &mut egui::Ui) {
        if let Some(note) = &self.note {
            ui.label(theme::soft(note.as_str()));
        }
        if let Some(error) = &self.error {
            theme::alert(ui, error);
        }
    }

    /// The pages, below the files that need a password or cannot be read.
    fn edit_area(&mut self, ui: &mut egui::Ui) {
        self.draw_notes(ui);
        if self.list.has_problems() {
            ui.scope(|ui| self.list.draw_problems(ui, Tool::Edit));
            ui.add_space(4.0);
        }
        if self.editor.is_empty() && self.list.is_reading() {
            ui.centered_and_justified(|ui| ui.spinner());
        }
        self.editor.draw(ui);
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
                    "The files are joined from top to bottom. Drag them to change the order.",
                ));
                ui.add_space(4.0);
                ui.label(theme::soft(
                    "Images get a page of their own. Each file gets a bookmark, so it is easy to find again.",
                ));
            }
            Tool::Edit => self.editor.draw_options(ui),
            Tool::Split => self.splitter.draw_options(ui),
            Tool::Unlock => {
                ui.label(theme::soft(
                    "Type the password next to each file. The copy opens without it.",
                ));
                ui.add_space(4.0);
                ui.label(theme::soft(
                    "You need to know the password. QuickConvert cannot find it out, and forgets it when you close the window.",
                ));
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

    /// How and where to save, and the big button.
    fn start_area(&mut self, ui: &mut egui::Ui, tool: Tool) {
        ui.add_space(10.0);
        if tool == Tool::Edit {
            ui.separator();
            ui.add_space(2.0);
            self.editor.draw_finish(ui);
        }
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
        ui.add_space(4.0);
        let count = self.list.items.len();
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let text = match tool {
            Tool::Edit => self.editor.button(),
            Tool::Split => self.splitter.button(),
            Tool::Merge => format!("Merge {count} file{}", plural(count)),
            Tool::Compress => format!("Compress {count} PDF{}", plural(count)),
            Tool::Unlock => format!("Unlock {count} PDF{}", plural(count)),
            Tool::PdfToImages => "Save as images".to_owned(),
            Tool::ImagesToPdf => "Make a PDF".to_owned(),
            Tool::ConvertImages => format!("Convert {count} image{}", plural(count)),
        };
        let missing = self.task(tool).err();
        // The line is always there, so that nothing jumps when it is needed.
        ui.label(theme::soft(missing.unwrap_or(" ")).size(13.5));
        let size = vec2(ui.available_width(), 48.0);
        if ui
            .add_enabled_ui(missing.is_none(), |ui| {
                theme::primary_button(ui, &text, size)
            })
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
        scene(ui.painter(), tool, rect.center(), 1.0, 1.0);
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
        let size = vec2(156.0, 34.0);
        let count = if tool.shows_pages() { 3.0 } else { 2.0 };
        ui.allocate_ui_with_layout(
            vec2(count * (size.x + 8.0) - 8.0, size.y),
            Layout::left_to_right(Align::Center),
            |ui| {
                let button =
                    |ui: &mut egui::Ui, text: &str| ui.add(egui::Button::new(text).min_size(size));
                if tool.shows_pages() && button(ui, "Back to the pages").clicked() {
                    self.stage = Stage::Files;
                }
                let again = button(ui, "Do more files");
                if again.on_hover_text(tool.name()).clicked() {
                    self.clear();
                }
                if button(ui, "All tools").clicked() {
                    self.go_back();
                }
            },
        );
        self.leave_with_escape(&ui);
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

/// The background of a card.
fn draw_sheet(ui: &egui::Ui, rect: Rect, response: &egui::Response) {
    let (fill, stroke) = if response.is_pointer_button_down_on() {
        (theme::CARBON_WASH, Stroke::new(2.0, theme::CARBON))
    } else if response.hovered() && ui.is_enabled() {
        (theme::SHEET, Stroke::new(2.0, theme::CARBON))
    } else {
        (theme::SHEET, Stroke::new(1.0, theme::LINE))
    };
    ui.painter()
        .rect(rect, 10, fill, stroke, StrokeKind::Inside);
}

/// The big card for the main tool.
fn draw_main_card(ui: &mut egui::Ui, rect: Rect) -> egui::Response {
    let response = card_response(ui, rect, Tool::Edit.name());
    draw_sheet(ui, rect, &response);
    let painter = ui.painter();
    let inner = rect.shrink(24.0);
    let button = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 46.0), inner.max);
    let fill = if response.hovered() {
        theme::CARBON_HOVER
    } else {
        theme::CARBON
    };
    painter.rect_filled(button, 6, fill);
    painter.text(
        button.center(),
        Align2::CENTER_CENTER,
        "Start editing",
        bold(16.0),
        theme::SHEET,
    );
    let rows = [
        (icon::STACK_PLUS, "Put PDFs and images together"),
        (icon::SQUARES_FOUR, "Move, turn and remove pages"),
        (icon::PENCIL_SIMPLE, "Draw, write and place images"),
        (icon::FLOPPY_DISK, "Split and compress when you save"),
    ];
    let mut y = button.top() - 18.0 - rows.len() as f32 * 26.0;
    let name = pos2(inner.left(), y - 66.0);
    painter.text(
        name,
        Align2::LEFT_TOP,
        Tool::Edit.name(),
        bold(25.0),
        theme::INK,
    );
    painter.text(
        name + vec2(0.0, 34.0),
        Align2::LEFT_TOP,
        Tool::Edit.about(),
        regular(15.0),
        theme::INK_SOFT,
    );
    for (symbol, text) in rows {
        let middle = pos2(inner.left(), y + 13.0);
        let font = regular(18.0);
        painter.text(middle, Align2::LEFT_CENTER, symbol, font, theme::CARBON);
        let place = middle + vec2(28.0, 0.0);
        painter.text(place, Align2::LEFT_CENTER, text, regular(14.5), theme::INK);
        y += 26.0;
    }
    // The picture gets what is left above the text.
    let room = Rect::from_min_max(rect.min, pos2(rect.right(), name.y));
    if room.height() > 120.0 {
        let size = (room.height() - 44.0).min(270.0);
        drawings::worked_page(painter, room.center() - vec2(size * 0.055, 0.0), size);
    }
    theme::focus_ring(ui, &response);
    response
}

fn draw_card(ui: &mut egui::Ui, rect: Rect, tool: Tool) -> egui::Response {
    let response = card_response(ui, rect, tool.name());
    draw_sheet(ui, rect, &response);
    let strength = if ui.is_enabled() { 1.0 } else { 0.7 };
    let painter = ui.painter();
    let symbol = pos2(rect.left() + 41.0, rect.center().y);
    drawings::symbol(painter, tool, symbol, strength);
    let left = rect.left() + 78.0;
    let width = rect.right() - 12.0 - left;
    let layout = |text: &str, font, color| painter.layout(text.to_owned(), font, color, width);
    let name = layout(tool.name(), bold(16.5), theme::INK);
    let about = layout(tool.about(), regular(13.5), theme::INK_SOFT);
    let (space, top) = (2.0, name.size().y);
    let y = rect.center().y - (top + space + about.size().y) / 2.0;
    painter.galley(pos2(left, y), name, theme::INK);
    painter.galley(pos2(left, y + top + space), about, theme::INK_SOFT);
    theme::focus_ring(ui, &response);
    response
}

/// Says that files can also come first.
fn draw_drop_card(ui: &mut egui::Ui, rect: Rect) -> egui::Response {
    let response = card_response(ui, rect, "Choose files first");
    let color = if response.hovered() {
        theme::CARBON
    } else {
        theme::INK_SOFT
    };
    let painter = ui.painter();
    drawings::drop_frame(painter, rect.shrink(1.0), color);
    let symbol = pos2(rect.left() + 41.0, rect.center().y);
    painter.text(
        symbol,
        Align2::CENTER_CENTER,
        icon::FILE_PLUS,
        regular(30.0),
        color,
    );
    let left = rect.left() + 78.0;
    let text = "Or drop your files here first, and pick a tool afterwards.".to_owned();
    let text = painter.layout(text, regular(13.5), color, rect.right() - 12.0 - left);
    painter.galley(
        pos2(left, rect.center().y - text.size().y / 2.0),
        text,
        color,
    );
    theme::focus_ring(ui, &response);
    response
}

fn card_response(ui: &mut egui::Ui, rect: Rect, name: &str) -> egui::Response {
    let enabled = ui.is_enabled();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.scope_id().with(name), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

impl eframe::App for QuickConvert {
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
