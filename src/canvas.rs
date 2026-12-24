//! One page at a time, to draw, write and place pictures on it.

use crate::Result;
use crate::files::READERS;
use crate::letters::writable;
use crate::marks::{Color, Image, Line, Mark, Photo, Text, back, turned};
use crate::palette::{Palette, WHITE};
use crate::sheets::{self, Previews, Sheet, View};
use crate::theme::{self, regular};
use eframe::egui::{
    self, Align, Align2, Event, Frame, Key, Layout, Margin, Modifiers, Pos2, Rect, Role, Sense,
    Shape, Stroke, StrokeKind, TextureHandle, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Free space around the page.
const MARGIN: f32 = 14.0;
/// Longest side of the picture of a page, in pixels.
const LONGEST: f32 = 4096.0;
const MAX_ZOOM: f32 = 5.0;
/// The mouse does not have to hit exactly. In points on the screen.
const SLACK: f32 = 6.0;

const INKS: [(&str, Color); 7] = [
    ("Black", [26, 26, 26]),
    ("Blue", [30, 64, 200]),
    ("Red", [205, 32, 32]),
    ("Green", [24, 128, 64]),
    ("Orange", [226, 112, 16]),
    ("Violet", [120, 50, 170]),
    ("White", WHITE),
];
/// White is missing, because nobody would see it.
const MARKERS: [(&str, Color); 5] = [
    ("Yellow", [255, 235, 90]),
    ("Light green", [175, 240, 145]),
    ("Light blue", [165, 218, 255]),
    ("Pink", [255, 185, 215]),
    ("Light orange", [255, 208, 135]),
];

/// What the mouse does on the page.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hand {
    Select,
    Pen,
    Marker,
    Text,
    Eraser,
}

#[derive(Clone, Copy)]
struct Style {
    color: Color,
    /// The width of a line, or the size of text, in points.
    size: f32,
}

/// Something to do with the pages. The editor does it, so that it can be undone.
pub enum Act {
    /// New marks for a page. Acts with the same name are undone together.
    Marks(u64, Vec<Arc<Mark>>, String),
    /// Copies a mark of this page to all others.
    Everywhere(u64, Arc<Mark>),
}

/// A mark that is being moved or scaled.
struct Dragged {
    before: Mark,
    now: Mark,
    /// Where the mouse was pressed, on the page.
    start: Pos2,
    scales: bool,
}

struct Typing {
    /// `None` for new text.
    index: Option<usize>,
    text: Text,
    has_focus: bool,
}

/// The page as sharp as the screen needs it.
struct Big {
    key: (u64, usize),
    scale: f32,
    texture: Option<TextureHandle>,
}

enum Answer {
    Page((u64, usize), f32, Option<egui::ColorImage>),
    Photo(u64, Result<Box<Photo>>),
}

pub struct Canvas {
    /// The page that is shown.
    sheet: u64,
    hand: Hand,
    pen: Style,
    marker: Style,
    text: Style,
    /// The colors for the pen and for text, and those for the marker.
    inks: Palette,
    markers: Palette,
    line: Option<Line>,
    selected: Option<usize>,
    dragged: Option<Dragged>,
    typing: Option<Typing>,
    /// Whether text was being typed when the mouse was pressed. Such a click only ends that.
    ends_typing: bool,
    /// Counts what the mouse does, to undo one thing at a time.
    gesture: u32,
    /// 1 shows the whole page.
    zoom: f32,
    /// What the zoom will be in the next picture.
    next_zoom: f32,
    scroll_to: Option<Vec2>,
    big: Option<Big>,
    drawing: bool,
    reading: usize,
    answers: (Sender<Answer>, Receiver<Answer>),
    /// Asks the window for a picture.
    pub wants_photo: bool,
    pub note: Option<String>,
}

impl Default for Canvas {
    fn default() -> Self {
        let style = |color: Color, size| Style { color, size };
        Canvas {
            sheet: 0,
            hand: Hand::Pen,
            pen: style(INKS[1].1, 2.0),
            marker: style(MARKERS[0].1, 14.0),
            text: style(INKS[0].1, 14.0),
            inks: Palette::new(&INKS),
            markers: Palette::new(&MARKERS),
            line: None,
            selected: None,
            dragged: None,
            typing: None,
            ends_typing: false,
            gesture: 0,
            zoom: 1.0,
            next_zoom: 1.0,
            scroll_to: None,
            big: None,
            drawing: false,
            reading: 0,
            answers: channel(),
            wants_photo: false,
            note: None,
        }
    }
}

impl Canvas {
    /// Shows another page.
    pub fn show(&mut self, sheet: u64) {
        if self.sheet != sheet {
            self.sheet = sheet;
            (self.zoom, self.next_zoom) = (1.0, 1.0);
            self.deselect();
        }
    }

    /// Forgets which mark was selected, because the marks are different now.
    pub fn deselect(&mut self) {
        self.selected = None;
        self.dragged = None;
        self.line = None;
    }

    pub fn is_busy(&self) -> bool {
        self.drawing || self.reading > 0
    }

    pub fn is_typing(&self) -> bool {
        self.typing.is_some()
    }

    /// The place of the page that is shown.
    fn place(&mut self, sheets: &[Sheet]) -> usize {
        let place = sheets.iter().position(|sheet| sheet.id == self.sheet);
        if place.is_none()
            && let Some(first) = sheets.first()
        {
            self.show(first.id);
        }
        place.unwrap_or(0)
    }

    /// Takes in what was done in the background.
    pub fn update(&mut self, ctx: &egui::Context, sheets: &[Sheet]) -> Option<Act> {
        while let Ok(answer) = self.answers.1.try_recv() {
            match answer {
                Answer::Page(key, scale, image) => {
                    self.drawing = false;
                    let options = egui::TextureOptions::LINEAR;
                    let load = |image| ctx.load_texture("big page", image, options);
                    let texture = image.map(load);
                    self.big = Some(Big {
                        key,
                        scale,
                        texture,
                    });
                }
                Answer::Photo(id, photo) => {
                    self.reading -= 1;
                    let sheet = sheets.iter().find(|sheet| sheet.id == id);
                    match (photo, sheet) {
                        (Ok(photo), Some(sheet)) => return Some(self.add_photo(*photo, sheet)),
                        (Err(error), _) => self.note = Some(error),
                        _ => {}
                    }
                }
            }
        }
        None
    }

    /// Reads a picture and puts it on the page that is shown.
    pub fn place_photo(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.reading += 1;
        self.note = None;
        let (tx, ctx, sheet) = (self.answers.0.clone(), ctx.clone(), self.sheet);
        READERS.spawn(move || {
            let work = || crate::images::read(&path).and_then(|bytes| Photo::read(&bytes));
            let photo = std::panic::catch_unwind(work)
                .unwrap_or_else(|_| Err("This image cannot be read.".to_owned()));
            let _ = tx.send(Answer::Photo(sheet, photo.map(Box::new)));
            ctx.request_repaint();
        });
    }

    /// Puts a picture into the middle of the page, not too big to see what is around it.
    fn add_photo(&mut self, photo: Photo, sheet: &Sheet) -> Act {
        let room = sheet.shown_size() * 0.4;
        let scale = (room / photo.size).min_elem().min(0.75);
        let mut image = Image {
            size: photo.size * scale,
            photo: Arc::new(photo),
            corner: Pos2::ZERO,
            turn: back(sheet.turn),
        };
        let middle = sheet.size().to_pos2() / 2.0;
        image.corner = middle - turned(image.size / 2.0, image.turn);
        self.hand = Hand::Select;
        self.show(sheet.id);
        self.selected = Some(sheet.marks.len());
        self.add(sheet, Mark::Image(image))
    }

    fn add(&mut self, sheet: &Sheet, mark: Mark) -> Act {
        let mut marks = sheet.marks.clone();
        marks.push(Arc::new(mark));
        self.done(sheet, marks)
    }

    /// Something that is undone on its own.
    fn done(&mut self, sheet: &Sheet, marks: Vec<Arc<Mark>>) -> Act {
        self.gesture += 1;
        Act::Marks(sheet.id, marks, String::new())
    }

    fn replace(&self, sheet: &Sheet, index: usize, mark: Mark, name: &str) -> Act {
        let mut marks = sheet.marks.clone();
        marks[index] = Arc::new(mark);
        Act::Marks(sheet.id, marks, format!("{name} {}", self.gesture))
    }

    fn remove_selected(&mut self, sheet: &Sheet) -> Option<Act> {
        let index = self
            .selected
            .take()
            .filter(|&index| index < sheet.marks.len())?;
        let mut marks = sheet.marks.clone();
        marks.remove(index);
        Some(self.done(sheet, marks))
    }

    /// Takes over what was typed.
    pub fn finish_typing(&mut self, sheets: &[Sheet]) -> Option<Act> {
        let Typing {
            index, mut text, ..
        } = self.typing.take()?;
        let sheet = sheets.iter().find(|sheet| sheet.id == self.sheet)?;
        let (good, missing) = writable(&text.text);
        if !missing.is_empty() {
            self.note = Some(format!("{missing} cannot be written, so it was left out."));
        }
        text.text = good.trim_end().to_owned();
        let is_empty = text.text.is_empty();
        let mark = Mark::Text(text);
        match index {
            None if is_empty => None,
            None => {
                self.selected = Some(sheet.marks.len());
                Some(self.add(sheet, mark))
            }
            Some(index) if is_empty => {
                self.selected = Some(index);
                self.remove_selected(sheet)
            }
            Some(index) => {
                self.selected = Some(index);
                let is_new = sheet.marks.get(index).is_some_and(|old| **old != mark);
                self.gesture += 1;
                is_new.then(|| self.replace(sheet, index, mark, "type"))
            }
        }
    }

    /// The tools and their settings, next to the page.
    pub fn draw_options(&mut self, ui: &mut egui::Ui, sheets: &[Sheet]) -> Option<Act> {
        let place = self.place(sheets);
        let sheet = sheets.get(place)?;
        let mut act = None;
        let mut hand = self.hand;
        let gap = 6.0;
        let size = vec2((ui.available_width() - 2.0 * gap) / 3.0, 54.0);
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        let tools = [
            (Some(Hand::Select), icon::CURSOR, "Select"),
            (Some(Hand::Pen), icon::PEN, "Pen"),
            (Some(Hand::Marker), icon::HIGHLIGHTER, "Marker"),
            (Some(Hand::Text), icon::TEXT_T, "Text"),
            (None, icon::IMAGE, "Image"),
            (Some(Hand::Eraser), icon::ERASER, "Eraser"),
        ];
        for row in tools.chunks(3) {
            ui.horizontal(|ui| {
                for &(tool, symbol, name) in row {
                    let chosen = tool == Some(self.hand);
                    if theme::tile(ui, size, symbol, name, chosen).clicked() {
                        match tool {
                            Some(tool) => hand = tool,
                            None => self.wants_photo = true,
                        }
                    }
                }
            });
        }
        if hand != self.hand {
            act = self.finish_typing(sheets);
            self.hand = hand;
            self.selected = None;
            self.note = None;
        }
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.add_space(4.0);

        let selected = self.selected.and_then(|index| sheet.marks.get(index));
        let selected = selected.map(|mark| (**mark).clone());
        if let Some(typing) = &mut self.typing {
            let style = &mut self.text;
            if draw_style(ui, style, &mut self.inks, "Size", 6.0..=96.0) {
                (typing.text.color, typing.text.size) = (style.color, style.size);
            }
        } else if let (Some(mark), Some(index)) = (selected, self.selected) {
            act = self
                .selection_options(ui, sheets, sheet, index, mark)
                .or(act);
        } else {
            let hint = match self.hand {
                Hand::Select => "Click something you added to move, change or remove it.",
                Hand::Pen => {
                    draw_style(ui, &mut self.pen, &mut self.inks, "Width", 0.5..=20.0);
                    if self.pen.color == WHITE {
                        "White covers what is below, but does not remove it from the file."
                    } else {
                        "Draw with the mouse or a pen. Hold Shift for a straight line."
                    }
                }
                Hand::Marker => {
                    draw_style(ui, &mut self.marker, &mut self.markers, "Width", 4.0..=40.0);
                    "What is below stays readable. Hold Shift for a straight line."
                }
                Hand::Text => {
                    draw_style(ui, &mut self.text, &mut self.inks, "Size", 6.0..=96.0);
                    "Click on the page and type. Enter starts a new line."
                }
                Hand::Eraser => "Click or drag over lines to remove them.",
            };
            ui.label(theme::soft(hint));
        }
        if self.reading > 0 {
            ui.spinner();
        }
        if let Some(note) = &self.note {
            ui.label(egui::RichText::new(note).color(theme::ALERT).size(13.5));
        }
        act
    }

    /// Settings for the mark that is selected.
    fn selection_options(
        &mut self,
        ui: &mut egui::Ui,
        sheets: &[Sheet],
        sheet: &Sheet,
        index: usize,
        mut mark: Mark,
    ) -> Option<Act> {
        let before = mark.clone();
        match &mut mark {
            Mark::Text(text) => {
                let mut style = Style {
                    color: text.color,
                    size: text.size,
                };
                if draw_style(ui, &mut style, &mut self.inks, "Size", 6.0..=96.0) {
                    (text.color, text.size) = (style.color, style.size);
                    self.text = style;
                }
            }
            Mark::Line(line) => {
                let mut style = Style {
                    color: line.color,
                    size: line.width,
                };
                let (colors, sizes) = if line.marker {
                    (&mut self.markers, 4.0..=40.0)
                } else {
                    (&mut self.inks, 0.5..=20.0)
                };
                if draw_style(ui, &mut style, colors, "Width", sizes) {
                    (line.color, line.width) = (style.color, style.size);
                }
            }
            Mark::Image(_) => {}
        }
        let mut act = (mark != before).then(|| self.replace(sheet, index, mark, "style"));
        ui.horizontal(|ui| {
            if theme::button(ui, &format!("{}  Delete", icon::TRASH)).clicked() {
                act = self.remove_selected(sheet);
            }
            if sheets.len() > 1 && theme::button(ui, "Copy to all pages").clicked() {
                self.gesture += 1;
                act = Some(Act::Everywhere(sheet.id, sheet.marks[index].clone()));
            }
        });
        let hint = match before {
            Mark::Text(_) => "Drag to move it. Double-click to change the text.",
            _ => "Drag to move it. Drag its corner to change the size.",
        };
        ui.label(theme::soft(hint));
        act
    }

    /// The page, with all others in a strip next to it.
    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        sheets: &[Sheet],
        previews: &mut Previews,
    ) -> Option<Act> {
        let place = self.place(sheets);
        let sheet = sheets.get(place)?;
        let (mut act, mut open) = (None, None);
        egui::Panel::left("strip")
            .exact_size(118.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new())
            .show(ui, |ui| open = draw_strip(ui, sheets, previews, place));
        egui::Panel::bottom("page bar")
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin {
                top: 6,
                ..Margin::ZERO
            }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(theme::soft(format!(
                        "Page {} of {}",
                        place + 1,
                        sheets.len()
                    )));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if theme::icon_button(ui, icon::MAGNIFYING_GLASS_PLUS, "Zoom in").clicked()
                        {
                            self.zoom_by(1.25);
                        }
                        let text = if self.zoom == 1.0 {
                            "Whole page".to_owned()
                        } else {
                            format!("{:.0}%", self.zoom * 100.0)
                        };
                        ui.label(theme::soft(text));
                        if theme::icon_button(ui, icon::MAGNIFYING_GLASS_MINUS, "Zoom out")
                            .clicked()
                        {
                            self.zoom_by(0.8);
                        }
                    });
                });
            });
        egui::CentralPanel::default()
            .frame(Frame::new())
            .show(ui, |ui| act = self.draw_page(ui, sheets, sheet, previews));

        let typing = ui.ctx().text_edit_focused();
        if ui.is_enabled() && !typing {
            let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
            for (key, by) in [(Key::PageUp, -1), (Key::PageDown, 1)] {
                if pressed(key) {
                    open = place.checked_add_signed(by);
                }
            }
            // Arrows also move sliders and lead from button to button.
            if ui.memory(|memory| memory.focused().is_none()) {
                act = act.or_else(|| self.keys(ui, sheet));
            }
        }
        if let Some(next) = open.and_then(|place| sheets.get(place)) {
            act = act.or_else(|| self.finish_typing(sheets));
            self.show(next.id);
        }
        act
    }

    /// Keys for the mark that is selected.
    fn keys(&mut self, ui: &egui::Ui, sheet: &Sheet) -> Option<Act> {
        let index = self.selected.filter(|&index| index < sheet.marks.len())?;
        let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if pressed(Key::Delete) || pressed(Key::Backspace) {
            return self.remove_selected(sheet);
        }
        if pressed(Key::Escape) {
            self.selected = None;
        }
        for (key, x, y) in [
            (Key::ArrowLeft, -1.0, 0.0),
            (Key::ArrowRight, 1.0, 0.0),
            (Key::ArrowUp, 0.0, -1.0),
            (Key::ArrowDown, 0.0, 1.0),
        ] {
            if pressed(key) {
                let mut mark = (*sheet.marks[index]).clone();
                mark.shift(turned(vec2(x, y), back(sheet.turn)));
                return Some(self.replace(sheet, index, mark, "nudge"));
            }
        }
        None
    }

    fn zoom_by(&mut self, factor: f32) {
        let zoom = (self.zoom * factor).clamp(1.0, MAX_ZOOM);
        // Almost the whole page means the whole page.
        self.next_zoom = if zoom < 1.05 { 1.0 } else { zoom };
    }

    fn draw_page(
        &mut self,
        ui: &mut egui::Ui,
        sheets: &[Sheet],
        sheet: &Sheet,
        previews: &mut Previews,
    ) -> Option<Act> {
        // The edges of a page should not look pale while drawing there.
        ui.spacing_mut().scroll.fade.strength = 0.0;
        let room = ui.available_rect_before_wrap();
        let shown = sheet.shown_size();
        let fit = ((room.size() - Vec2::splat(2.0 * MARGIN)) / shown).min_elem();
        let fit = fit.max(0.02);
        let content = |zoom: f32| {
            let size = shown * fit * zoom + Vec2::splat(2.0 * MARGIN);
            size.max(room.size())
        };
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let pointer = pointer.filter(|&at| room.contains(at));
        let factor = ui.input(|i| i.zoom_delta());
        if pointer.is_some() && factor != 1.0 {
            self.zoom_by(factor);
        }
        let (zoom, next_zoom) = (self.zoom, self.next_zoom);
        let mut area = egui::ScrollArea::both()
            .id_salt("page")
            .auto_shrink(false)
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Never,
                ..Default::default()
            });
        if let Some(offset) = self.scroll_to.take() {
            area = area.scroll_offset(offset);
        }
        let output = area.show(ui, |ui| {
            // The room for the next picture has to be there already. If not, the scroll area takes
            // the new place for a mistake, and slowly goes back.
            let size = content(zoom).max(content(next_zoom));
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let view = View::new(sheet, rect.min + content(zoom) / 2.0, fit * zoom);
            (view, self.draw_paper(ui, &view, sheets, sheet, previews))
        });
        let (view, act) = output.inner;
        if next_zoom != zoom {
            self.zoom = next_zoom;
            // The same place of the page stays below the pointer, or in the middle.
            let at = pointer.unwrap_or(room.center());
            let from_middle = (at - view.rect.center()) * (next_zoom / zoom);
            let size = content(next_zoom);
            let offset = size / 2.0 + from_middle - (at - room.min);
            self.scroll_to = Some(offset.clamp(Vec2::ZERO, size - room.size()));
            ui.ctx().request_repaint();
        }
        act
    }

    /// The picture of the page. While it is being drawn, the small one has to do.
    fn texture(
        &mut self,
        ctx: &egui::Context,
        sheet: &Sheet,
        scale: f32,
        previews: &mut Previews,
    ) -> Option<TextureHandle> {
        let key = (sheet.file, sheet.page);
        let scale = scale.min(LONGEST / sheet.size().max_elem());
        let current = self.big.as_ref().filter(|big| big.key == key);
        let is_sharp = current.is_some_and(|big| (big.scale / scale - 1.0).abs() < 0.02);
        if !is_sharp && !self.drawing {
            self.drawing = true;
            let (tx, ctx, pages) = (self.answers.0.clone(), ctx.clone(), sheet.pages.clone());
            READERS.spawn(move || {
                let image = pages.draw(key.1, scale, &crate::render::Cache::new()).ok();
                let image = image.as_ref().map(sheets::without_white);
                let _ = tx.send(Answer::Page(key, scale, image));
                ctx.request_repaint();
            });
        }
        let current = self.big.as_ref().filter(|big| big.key == key);
        let current = current.and_then(|big| big.texture.clone());
        current.or_else(|| previews.get(ctx, sheet))
    }

    fn draw_paper(
        &mut self,
        ui: &mut egui::Ui,
        view: &View,
        sheets: &[Sheet],
        sheet: &Sheet,
        previews: &mut Previews,
    ) -> Option<Act> {
        let ctx = ui.ctx().clone();
        let scale = view.scale * ctx.pixels_per_point();
        let texture = self.texture(&ctx, sheet, scale, previews);
        let draws = matches!(self.hand, Hand::Pen | Hand::Marker | Hand::Eraser);
        // Lines start right where the mouse is pressed, everything else can also be a click.
        let sense = if draws {
            Sense::DRAG
        } else {
            Sense::CLICK | Sense::DRAG
        };
        let response = ui.interact(view.rect, ui.scope_id().with("paper"), sense);
        response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "Page to draw on"));
        if ui.input(|i| i.pointer.any_pressed()) {
            self.ends_typing = self.typing.is_some();
        }
        let mut act = if draws {
            self.draw_line(ui, view, sheet, &response)
        } else {
            self.move_marks(ui, view, sheets, sheet, &response)
        };

        // What is being changed is shown as it looks right now.
        let mut marks = sheet.marks.clone();
        if let Some(line) = &self.line {
            marks.push(Arc::new(Mark::Line(line.clone())));
        }
        if let (Some(dragged), Some(index)) = (&self.dragged, self.selected)
            && let Some(mark) = marks.get_mut(index)
        {
            *mark = Arc::new(dragged.now.clone());
        }
        if let Some(index) = self.typing.as_ref().and_then(|typing| typing.index)
            && index < marks.len()
        {
            marks.remove(index);
        }
        // What was just finished must not disappear until the next picture.
        if let Some(Act::Marks(_, new, _)) = &act {
            marks.clone_from(new);
        }
        sheets::paint(ui.painter(), view, sheet, &marks, texture.as_ref(), 1.0);
        if self.typing.is_some() {
            act = act.or_else(|| self.type_text(ui, view, sheets));
        } else if let Some(mark) = self.selected_mark(sheet) {
            draw_frame(ui, view, &mark);
        }
        if draws
            && let Some(at) = response.hover_pos()
            && self.hand != Hand::Eraser
        {
            let style = if self.hand == Hand::Pen {
                self.pen
            } else {
                self.marker
            };
            let radius = (style.size * view.scale / 2.0).max(1.5);
            let clip = ui.clip_rect().intersect(view.rect);
            let inside = ui.painter().with_clip_rect(clip);
            inside.circle_stroke(at, radius, Stroke::new(1.0, theme::INK_SOFT));
        }
        act
    }

    fn selected_mark(&self, sheet: &Sheet) -> Option<Mark> {
        match &self.dragged {
            Some(dragged) => Some(dragged.now.clone()),
            None => Some((**sheet.marks.get(self.selected?)?).clone()),
        }
    }

    /// The pen, the marker and the eraser.
    fn draw_line(
        &mut self,
        ui: &egui::Ui,
        view: &View,
        sheet: &Sheet,
        response: &egui::Response,
    ) -> Option<Act> {
        if response.hovered() {
            ui.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        let mut places: Vec<Pos2> = Vec::new();
        if response.drag_started() {
            self.gesture += 1;
            self.selected = None;
            places.extend(ui.input(|i| i.pointer.press_origin()));
        }
        if response.dragged() || response.drag_stopped() {
            // A fast hand moves more than once until the next picture.
            ui.input(|i| {
                places.extend(i.events.iter().filter_map(|event| match event {
                    Event::PointerMoved(at) => Some(*at),
                    _ => None,
                }));
            });
        }
        let places = places.into_iter().map(|at| view.to_page(at));
        if self.hand == Hand::Eraser {
            let mut marks = sheet.marks.clone();
            for at in places {
                let slack = SLACK / view.scale;
                marks.retain(|mark| !(matches!(**mark, Mark::Line(_)) && mark.is_at(at, slack)));
            }
            let name = format!("erase {}", self.gesture);
            return (marks.len() < sheet.marks.len()).then(|| Act::Marks(sheet.id, marks, name));
        }
        let marker = self.hand == Hand::Marker;
        let style = if marker { self.marker } else { self.pen };
        for at in places {
            let line = self.line.get_or_insert_with(|| Line {
                points: Vec::new(),
                width: style.size,
                color: style.color,
                marker,
            });
            if ui.input(|i| i.modifiers.shift) && !line.points.is_empty() {
                line.points.truncate(1);
                line.points.push(at);
            } else {
                line.draw_to(at, 1.5 / view.scale);
            }
        }
        if !response.drag_stopped() {
            return None;
        }
        let line = self.line.take()?;
        Some(self.add(sheet, Mark::Line(line)))
    }

    /// Selecting, moving and scaling, and where new text goes.
    fn move_marks(
        &mut self,
        ui: &egui::Ui,
        view: &View,
        sheets: &[Sheet],
        sheet: &Sheet,
        response: &egui::Response,
    ) -> Option<Act> {
        let mark_at = |at: Pos2| {
            let (at, slack) = (view.to_page(at), SLACK / view.scale);
            // The one on top counts.
            sheet.marks.iter().rposition(|mark| mark.is_at(at, slack))
        };
        let frame = self.selected_mark(sheet).map(|mark| mark.frame());
        let handle = frame.map(|frame| view.to_screen(frame.at(1.0, 1.0)));
        let on_handle = |at: Pos2| handle.is_some_and(|handle| handle.distance(at) < 13.0);
        if let Some(at) = response.hover_pos() {
            let icon = if on_handle(at) {
                egui::CursorIcon::ResizeNwSe
            } else if mark_at(at).is_some() {
                egui::CursorIcon::Move
            } else if self.hand == Hand::Text {
                egui::CursorIcon::Text
            } else {
                egui::CursorIcon::Default
            };
            ui.set_cursor_icon(icon);
        }

        let origin = ui.input(|i| i.pointer.press_origin());
        if response.drag_started()
            && let Some(origin) = origin
        {
            let scales = on_handle(origin);
            if !scales {
                self.selected = mark_at(origin);
            }
            let mark = self.selected.and_then(|index| sheet.marks.get(index));
            if let Some(mark) = mark {
                self.gesture += 1;
                self.dragged = Some(Dragged {
                    before: (**mark).clone(),
                    now: (**mark).clone(),
                    start: view.to_page(origin),
                    scales,
                });
            }
        }
        if let (Some(dragged), Some(at)) = (&mut self.dragged, response.interact_pointer_pos()) {
            let at = view.to_page(at);
            dragged.now = dragged.before.clone();
            if dragged.scales {
                let frame = dragged.before.frame();
                let (from, to) = (dragged.start - frame.corner, at - frame.corner);
                let factor = to.dot(from) / from.length_sq().max(0.01);
                dragged.now.scale(factor);
            } else {
                dragged.now.shift(at - dragged.start);
            }
        }
        if response.drag_stopped() {
            let dragged = self.dragged.take()?;
            let index = self.selected?;
            return Some(self.replace(sheet, index, dragged.now, "drag"));
        }

        let at = response.interact_pointer_pos()?;
        let clicked = mark_at(at);
        if response.clicked() && self.ends_typing {
            self.ends_typing = false;
            return self.finish_typing(sheets);
        }
        let is_text = |index: usize| match &**sheet.marks.get(index)? {
            Mark::Text(text) => Some((index, text.clone())),
            _ => None,
        };
        let types = response.double_clicked() || response.clicked() && self.hand == Hand::Text;
        if types && let Some((index, text)) = clicked.and_then(is_text) {
            self.start_typing(Some(index), text);
        } else if response.clicked() {
            self.selected = clicked;
            if self.hand == Hand::Text && clicked.is_none() {
                let turn = back(sheet.turn);
                // The first line starts at the height of the click.
                let up = crate::letters::line_metrics().1 * self.text.size / 2.0;
                let text = Text {
                    text: String::new(),
                    size: self.text.size,
                    color: self.text.color,
                    corner: view.to_page(at) - turned(vec2(0.0, up), turn),
                    turn,
                };
                self.start_typing(None, text);
            }
        }
        None
    }

    fn start_typing(&mut self, index: Option<usize>, text: Text) {
        self.note = None;
        self.selected = None;
        self.text = Style {
            color: text.color,
            size: text.size,
        };
        self.typing = Some(Typing {
            index,
            text,
            has_focus: false,
        });
    }

    /// The text field on the page.
    fn type_text(&mut self, ui: &mut egui::Ui, view: &View, sheets: &[Sheet]) -> Option<Act> {
        let typing = self.typing.as_mut()?;
        let style = typing.text.clone();
        let (_, down) = sheets::lay_out(ui.ctx(), &style, "A", view.scale);
        let place = view.to_screen(style.corner) + vec2(0.0, down);
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _: f32| {
            sheets::lay_out(ui.ctx(), &style, text.as_str(), view.scale).0
        };
        let behind = ui.painter().add(Shape::Noop);
        let mut field = ui.new_child(
            UiBuilder::new()
                .id_salt("text on page")
                .max_rect(Rect::from_min_size(place, Vec2::splat(20_000.0)))
                .layout(Layout::top_down(Align::Min)),
        );
        let output = egui::TextEdit::multiline(&mut typing.text.text)
            .id(egui::Id::unique("text on page"))
            .frame(Frame::NONE)
            .margin(Margin::ZERO)
            .desired_rows(1)
            .desired_width(20.0)
            .clip_text(false)
            .layouter(&mut layouter)
            .show(&mut field);
        let field = output.response.response;
        let shown = Rect::from_min_size(place, output.galley.size().max(vec2(6.0, 0.0)));
        let stroke = Stroke::new(1.5, theme::CARBON);
        let edge = Shape::rect_stroke(shown.expand(5.0), 4, stroke, StrokeKind::Outside);
        ui.painter().set(behind, edge);
        if !typing.has_focus {
            typing.has_focus = true;
            field.request_focus();
            return None;
        }
        if field.lost_focus() {
            return self.finish_typing(sheets);
        }
        None
    }
}

/// The frame around the selected mark, with a corner to scale it.
fn draw_frame(ui: &egui::Ui, view: &View, mark: &Mark) {
    let frame = mark.frame();
    let mut corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)]
        .map(|(x, y)| view.to_screen(frame.at(x, y)));
    let middle = view.to_screen(frame.at(0.5, 0.5));
    for corner in &mut corners {
        let out = *corner - middle;
        *corner += vec2(out.x.signum(), out.y.signum()) * 3.0;
    }
    let stroke = Stroke::new(1.5, theme::CARBON);
    ui.painter()
        .extend(Shape::dashed_line(&corners, stroke, 5.0, 4.0));
    ui.painter().circle(
        view.to_screen(frame.at(1.0, 1.0)),
        6.5,
        theme::SHEET,
        Stroke::new(2.0, theme::CARBON),
    );
}

/// Colors and a size. Returns whether something was changed.
fn draw_style(
    ui: &mut egui::Ui,
    style: &mut Style,
    colors: &mut Palette,
    size: &str,
    sizes: std::ops::RangeInclusive<f32>,
) -> bool {
    ui.label(theme::strong("Color"));
    let changed = colors.draw(ui, &mut style.color);
    let label = ui.label(theme::strong(size));
    let slider = egui::Slider::new(&mut style.size, sizes)
        .step_by(0.5)
        .custom_formatter(|size, _| size.to_string())
        .logarithmic(true)
        .trailing_fill(true);
    let slid = ui.scope(|ui| {
        ui.spacing_mut().slider_width = ui.available_width() - 70.0;
        // The rail would be white on white.
        ui.visuals_mut().widgets.inactive.bg_fill = theme::LINE;
        ui.visuals_mut().selection.bg_fill = theme::CARBON;
        ui.add(slider).labelled_by(label.id).changed()
    });
    changed | slid.inner
}

/// All pages below each other. Returns the one that was clicked.
fn draw_strip(
    ui: &mut egui::Ui,
    sheets: &[Sheet],
    previews: &mut Previews,
    current: usize,
) -> Option<usize> {
    const HEIGHT: f32 = 138.0;
    let mut open = None;
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    egui::ScrollArea::vertical()
        .id_salt("strip")
        .auto_shrink(false)
        .show_rows(ui, HEIGHT, sheets.len(), |ui, shown| {
            for place in shown {
                let sheet = &sheets[place];
                let size = vec2(ui.available_width() - 14.0, HEIGHT);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                let (cell, chosen) = (rect.shrink2(vec2(2.0, 3.0)), place == current);
                let name = format!("Show page {}", place + 1);
                response
                    .widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, &name));
                if chosen {
                    let stroke = Stroke::new(2.0, theme::CARBON);
                    let fill = theme::CARBON_WASH;
                    ui.painter().rect(cell, 8, fill, stroke, StrokeKind::Inside);
                } else if response.hovered() {
                    let stroke = Stroke::new(1.0, theme::CARBON);
                    ui.painter()
                        .rect_stroke(cell, 8, stroke, StrokeKind::Inside);
                }
                let low = vec2(8.0, 24.0);
                let room = Rect::from_min_max(cell.min + vec2(8.0, 8.0), cell.max - low);
                let preview = previews.get(ui.ctx(), sheet);
                let view = View::fit(sheet, room);
                let texture = preview.as_ref();
                sheets::paint(ui.painter(), &view, sheet, &sheet.marks, texture, 1.0);
                let color = if chosen {
                    theme::CARBON
                } else {
                    theme::INK_SOFT
                };
                ui.painter().text(
                    pos2(cell.center().x, cell.bottom() - 12.0),
                    Align2::CENTER_CENTER,
                    place + 1,
                    regular(13.0),
                    color,
                );
                theme::focus_ring(ui, &response);
                if response.clicked() {
                    open = Some(place);
                }
            }
        });
    open
}
