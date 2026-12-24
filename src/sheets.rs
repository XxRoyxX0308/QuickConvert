//! Pages as the window shows them, with everything that was put on them.

use crate::files::{Item, READERS};
use crate::letters;
use crate::marks::{Mark, Text, back, turned};
use crate::output::file_name;
use crate::render::Pages;
use crate::theme;
use eframe::egui::{
    self, Color32, ColorImage, Galley, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind,
    TextureHandle, Vec2, epaint::TextShape, pos2, text::LayoutJob, vec2,
};
use image::RgbImage;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Longest side of a page preview in pixels.
const PREVIEW: f32 = 260.0;
/// Few pages are drawn at the same time, so that fast scrolling does not leave a long queue.
const AT_ONCE: usize = 6;

/// A page of the new PDF.
#[derive(Clone)]
pub struct Sheet {
    /// Stays the same when the page is moved or changed.
    pub id: u64,
    /// The file it comes from, by its number in the list.
    pub file: u64,
    pub name: Arc<str>,
    pub pages: Arc<Pages>,
    /// Its number in the file, counted from 0.
    pub page: usize,
    pub turn: u16,
    pub marks: Vec<Arc<Mark>>,
}

impl Sheet {
    /// All pages of a file. Nothing if it is not open yet.
    pub fn all_of(item: &Item, next_id: &mut u64) -> Vec<Sheet> {
        let Some(pages) = &item.pages else {
            return Vec::new();
        };
        let name: Arc<str> = file_name(&item.path).into();
        let sheet = |page| {
            *next_id += 1;
            Sheet {
                id: *next_id,
                file: item.id,
                name: name.clone(),
                pages: pages.clone(),
                page,
                turn: 0,
                marks: Vec::new(),
            }
        };
        (0..pages.count()).map(sheet).collect()
    }

    /// Whether this is the page as it was in the file.
    pub fn is_untouched(&self) -> bool {
        self.turn == 0 && self.marks.is_empty()
    }

    /// Width and height in points, before turning it.
    pub fn size(&self) -> Vec2 {
        Vec2::from(self.pages.size(self.page))
    }

    /// Width and height in points, as it is seen.
    pub fn shown_size(&self) -> Vec2 {
        turned(self.size(), self.turn).abs()
    }
}

/// Leads from places on a page to places on the screen, and back.
#[derive(Clone, Copy)]
pub struct View {
    /// Where the page is on the screen.
    pub rect: Rect,
    /// How many points on the screen a point on the page takes.
    pub scale: f32,
    pub turn: u16,
    size: Vec2,
}

impl View {
    pub fn new(sheet: &Sheet, center: Pos2, scale: f32) -> View {
        View {
            rect: Rect::from_center_size(center, sheet.shown_size() * scale),
            scale,
            turn: sheet.turn,
            size: sheet.size(),
        }
    }

    /// As big as possible in the middle of `room`.
    pub fn fit(sheet: &Sheet, room: Rect) -> View {
        let scale = room.size() / sheet.shown_size();
        View::new(sheet, room.center(), scale.min_elem())
    }

    pub fn to_screen(&self, point: Pos2) -> Pos2 {
        let from_middle = point.to_vec2() - self.size / 2.0;
        self.rect.center() + turned(from_middle, self.turn) * self.scale
    }

    pub fn to_page(&self, point: Pos2) -> Pos2 {
        let from_middle = turned(point - self.rect.center(), back(self.turn)) / self.scale;
        (from_middle + self.size / 2.0).to_pos2()
    }
}

/// Small pictures of pages, which are drawn when they are needed for the first time.
pub struct Previews {
    /// `None` means that the page is being drawn, or cannot be drawn.
    done: HashMap<(u64, usize), Option<TextureHandle>>,
    drawing: usize,
    answers: (Sender<Answer>, Receiver<Answer>),
}

type Answer = ((u64, usize), Option<ColorImage>);

impl Default for Previews {
    fn default() -> Self {
        Previews {
            done: HashMap::new(),
            drawing: 0,
            answers: channel(),
        }
    }
}

impl Previews {
    pub fn update(&mut self, ctx: &egui::Context) {
        while let Ok((key, preview)) = self.answers.1.try_recv() {
            self.drawing -= 1;
            let options = egui::TextureOptions::LINEAR;
            let load = |image| ctx.load_texture("page", image, options);
            self.done.insert(key, preview.map(load));
        }
    }

    pub fn is_busy(&self) -> bool {
        self.drawing > 0
    }

    pub fn get(&mut self, ctx: &egui::Context, sheet: &Sheet) -> Option<TextureHandle> {
        let key = (sheet.file, sheet.page);
        if let Some(preview) = self.done.get(&key) {
            return preview.clone();
        }
        if self.drawing < AT_ONCE {
            self.drawing += 1;
            self.done.insert(key, None);
            let (tx, ctx, pages) = (self.answers.0.clone(), ctx.clone(), sheet.pages.clone());
            READERS.spawn(move || {
                let preview = pages.draw_small(key.1, PREVIEW).ok();
                let _ = tx.send((key, preview.as_ref().map(without_white)));
                ctx.request_repaint();
            });
        }
        None
    }
}

/// Makes the white of a page see-through. On white paper it looks the same as before, and markers
/// can go below the text, as they do on real paper.
pub fn without_white(image: &RgbImage) -> ColorImage {
    let pixels = image.pixels().map(|pixel| {
        let [r, g, b] = pixel.0;
        let white = r.min(g).min(b);
        Color32::from_rgba_premultiplied(r - white, g - white, b - white, 255 - white)
    });
    let size = [image.width() as usize, image.height() as usize];
    ColorImage::new(size, pixels.collect())
}

/// Draws a page with these marks on it.
pub fn paint(
    painter: &Painter,
    view: &View,
    sheet: &Sheet,
    marks: &[Arc<Mark>],
    texture: Option<&TextureHandle>,
    strength: f32,
) {
    let edge = Stroke::new(1.0, theme::LINE);
    painter.rect(view.rect, 0, theme::SHEET, edge, StrokeKind::Outside);
    let inside = painter.with_clip_rect(painter.clip_rect().intersect(view.rect));
    let is_marker = |mark: &&Arc<Mark>| matches!(&***mark, Mark::Line(line) if line.marker);
    for mark in marks.iter().filter(is_marker) {
        paint_mark(&inside, view, mark);
    }
    if let Some(texture) = texture {
        let size = sheet.size();
        let at = |x: f32, y: f32| view.to_screen(pos2(x * size.x, y * size.y));
        let tint = Color32::WHITE.gamma_multiply(strength);
        inside.add(picture(texture, at, tint));
    }
    for mark in marks.iter().filter(|mark| !is_marker(mark)) {
        paint_mark(&inside, view, mark);
    }
}

/// A picture whose corners can be anywhere.
fn picture(texture: &TextureHandle, at: impl Fn(f32, f32) -> Pos2, tint: Color32) -> Shape {
    let mut mesh = Mesh::with_texture(texture.id());
    for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: at(x, y),
            uv: pos2(x, y),
            color: tint,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    Shape::mesh(mesh)
}

pub fn color(color: [u8; 3]) -> Color32 {
    let [r, g, b] = color;
    Color32::from_rgb(r, g, b)
}

fn paint_mark(painter: &Painter, view: &View, mark: &Mark) {
    match mark {
        Mark::Line(line) => {
            let (width, color) = (line.width * view.scale, color(line.color));
            let points = line.smooth(2.0 / view.scale);
            let points: Vec<Pos2> = points.into_iter().map(|p| view.to_screen(p)).collect();
            // A pen has round ends.
            if !line.marker || points.len() == 1 {
                for end in [points.first(), points.last()].into_iter().flatten() {
                    painter.circle_filled(*end, width / 2.0, color);
                }
            }
            painter.add(Shape::line(points, Stroke::new(width, color)));
        }
        Mark::Text(text) => {
            let (galley, down) = lay_out(painter.ctx(), text, &text.text, view.scale);
            let turn = (view.turn + text.turn) % 360;
            let place = view.to_screen(text.corner) + turned(vec2(0.0, down), turn);
            let shape = TextShape::new(place, galley, theme::INK);
            painter.add(shape.with_angle((turn as f32).to_radians()));
        }
        Mark::Image(image) => {
            let texture = image.photo.texture(painter.ctx());
            let frame = mark.frame();
            let at = |x, y| view.to_screen(frame.at(x, y));
            painter.add(picture(texture, at, Color32::WHITE));
        }
    }
}

/// Lays out text like in the PDF. Also returns how far down it has to go, so that the letters
/// stand at the same height.
pub fn lay_out(ctx: &egui::Context, style: &Text, text: &str, scale: f32) -> (Arc<Galley>, f32) {
    let size = style.size * scale;
    let (ascent, line_height) = letters::line_metrics();
    let mut job = LayoutJob::default();
    let format = egui::TextFormat {
        font_id: theme::on_page(size),
        line_height: Some(line_height * size),
        color: color(style.color),
        ..Default::default()
    };
    job.append(text, 0.0, format);
    let galley = ctx.fonts_mut(|fonts| fonts.layout_job(job));
    let first = galley.rows.first().and_then(|row| {
        let glyph = row.glyphs.first()?;
        Some(row.pos.y + glyph.pos.y)
    });
    let down = first.map_or(0.0, |first| ascent * size - first);
    (galley, down)
}
