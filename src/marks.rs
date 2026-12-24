//! What people put on pages: lines, text and pictures.
//!
//! All places are in points from the upper left corner of the page, as it looks before someone
//! turns it in the editor. So everything stays where it is on the page, whichever way it is turned.

use crate::letters::{self, Letters};
use crate::pdf::Picture;
use crate::{Result, images};
use eframe::egui::{self, Pos2, Rect, TextureHandle, Vec2, vec2};
use image::DynamicImage;
use std::sync::{Arc, OnceLock};

pub type Color = [u8; 3];

/// Text gets no smaller than this, and pictures neither.
const SMALLEST: f32 = 4.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Line(Line),
    Text(Text),
    Image(Image),
}

/// Something that was drawn by hand.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub points: Vec<Pos2>,
    pub width: f32,
    pub color: Color,
    /// Whether what is below shines through, as with a marker.
    pub marker: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub text: String,
    pub size: f32,
    pub color: Color,
    /// The upper left corner, when looking at the text upright.
    pub corner: Pos2,
    /// How far the text is turned clockwise: 0, 90, 180 or 270 degrees.
    pub turn: u16,
}

#[derive(Clone, Debug)]
pub struct Image {
    pub photo: Arc<Photo>,
    pub size: Vec2,
    pub corner: Pos2,
    pub turn: u16,
}

impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.photo, &other.photo)
            && (self.size, self.corner, self.turn) == (other.size, other.corner, other.turn)
    }
}

/// A picture that can be put on pages.
pub struct Photo {
    pub packed: Picture,
    /// Width and height in pixels, upright.
    pub size: Vec2,
    /// A smaller version for the window.
    preview: DynamicImage,
    texture: OnceLock<TextureHandle>,
}

impl std::fmt::Debug for Photo {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Photo {:?}", self.size)
    }
}

impl Photo {
    pub fn read(bytes: &[u8]) -> Result<Photo> {
        const PREVIEW: u32 = 1200;
        let packed = Picture::pack(bytes)?;
        let picture = images::decode(bytes)?;
        let is_big = picture.image.width().max(picture.image.height()) > PREVIEW;
        let mut preview = if is_big {
            picture.image.thumbnail(PREVIEW, PREVIEW)
        } else {
            picture.image
        };
        preview.apply_orientation(picture.orientation);
        let (width, height) = packed.upright_size();
        Ok(Photo {
            packed,
            size: vec2(width as f32, height as f32),
            preview,
            texture: OnceLock::new(),
        })
    }

    pub fn texture(&self, ctx: &egui::Context) -> &TextureHandle {
        self.texture.get_or_init(|| {
            let options = egui::TextureOptions::LINEAR;
            let preview = crate::files::to_egui(&self.preview);
            ctx.load_texture("photo", preview, options)
        })
    }
}

/// Turns a direction clockwise by 0, 90, 180 or 270 degrees.
pub fn turned(v: Vec2, turn: u16) -> Vec2 {
    match turn {
        90 => vec2(-v.y, v.x),
        180 => -v,
        270 => vec2(v.y, -v.x),
        _ => v,
    }
}

pub fn back(turn: u16) -> u16 {
    (360 - turn) % 360
}

/// The box around a mark.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub corner: Pos2,
    pub size: Vec2,
    pub turn: u16,
}

impl Frame {
    /// A place in the box. 0, 0 is its upper left corner, and 1, 1 the lower right one.
    pub fn at(&self, x: f32, y: f32) -> Pos2 {
        self.corner + turned(self.size * vec2(x, y), self.turn)
    }

    pub fn contains(&self, point: Pos2, slack: f32) -> bool {
        let inside = turned(point - self.corner, back(self.turn)).to_pos2();
        Rect::from_min_size(Pos2::ZERO, self.size)
            .expand(slack)
            .contains(inside)
    }
}

impl Mark {
    /// Markers go below everything else that is put on a page, in the window and in the PDF.
    pub fn is_marker(&self) -> bool {
        matches!(self, Mark::Line(line) if line.marker)
    }

    pub fn frame(&self) -> Frame {
        match self {
            Mark::Line(line) => {
                let area = Rect::from_points(&line.points).expand(line.width / 2.0);
                Frame {
                    corner: area.min,
                    size: area.size(),
                    turn: 0,
                }
            }
            Mark::Text(text) => Frame {
                corner: text.corner,
                size: Vec2::from(letters::measure(&text.text)) * text.size,
                turn: text.turn,
            },
            Mark::Image(image) => Frame {
                corner: image.corner,
                size: image.size,
                turn: image.turn,
            },
        }
    }

    /// Whether a point is on the mark, or not further away than `slack`.
    pub fn is_at(&self, point: Pos2, slack: f32) -> bool {
        match self {
            Mark::Line(line) => {
                let near = line.width / 2.0 + slack;
                let close = |a: Pos2, b: Pos2| {
                    let (along, to) = (b - a, point - a);
                    let part = (to.dot(along) / along.length_sq().max(1e-6)).clamp(0.0, 1.0);
                    (to - along * part).length() <= near
                };
                match line.points.as_slice() {
                    [only] => close(*only, *only),
                    points => points.windows(2).any(|pair| close(pair[0], pair[1])),
                }
            }
            _ => self.frame().contains(point, slack),
        }
    }

    pub fn shift(&mut self, by: Vec2) {
        match self {
            Mark::Line(line) => line.points.iter_mut().for_each(|point| *point += by),
            Mark::Text(Text { corner, .. }) | Mark::Image(Image { corner, .. }) => *corner += by,
        }
    }

    /// Makes the mark bigger or smaller. Its upper left corner stays where it is.
    pub fn scale(&mut self, factor: f32) {
        let frame = self.frame();
        let factor = factor.max(match self {
            Mark::Text(text) => SMALLEST / text.size,
            _ => SMALLEST / frame.size.max_elem().max(0.1),
        });
        match self {
            Mark::Line(line) => {
                // The box also has room for the width of the line.
                let start = frame.corner + Vec2::splat(line.width / 2.0);
                for point in &mut line.points {
                    *point = start + (*point - start) * factor;
                }
            }
            Mark::Text(text) => text.size = (text.size * factor).min(200.0),
            Mark::Image(image) => image.size *= factor,
        }
    }

    /// The same mark on another page. `place` finds the place there, and `turn` is how much
    /// further it has to be turned.
    pub fn moved(&self, place: impl Fn(Pos2) -> Pos2, turn: u16) -> Mark {
        let mut mark = self.clone();
        match &mut mark {
            Mark::Line(line) => {
                for point in &mut line.points {
                    *point = place(*point);
                }
            }
            Mark::Text(Text {
                corner, turn: own, ..
            })
            | Mark::Image(Image {
                corner, turn: own, ..
            }) => {
                *corner = place(*corner);
                *own = (*own + turn) % 360;
            }
        }
        mark
    }
}

/// A piece of a smooth line: where it bends to, and where it ends.
type Bend = (Pos2, Pos2);

impl Line {
    /// Adds a point, unless it is so close to the last one that it would only make the line shaky.
    pub fn draw_to(&mut self, point: Pos2, closest: f32) {
        if self
            .points
            .last()
            .is_none_or(|last| last.distance(point) >= closest)
        {
            self.points.push(point);
        }
    }

    /// Hands are not steady, so the line only passes between the points instead of through them.
    fn bends(&self) -> Vec<Bend> {
        let middle = |pair: &[Pos2]| pair[0] + (pair[1] - pair[0]) / 2.0;
        let mut bends: Vec<Bend> = self
            .points
            .windows(3)
            .map(|three| (three[1], middle(&three[1..])))
            .collect();
        if let [.., before, last] = *self.points.as_slice() {
            let start = middle(&[before, last]);
            bends.push((middle(&[start, last]), last));
        }
        bends
    }

    /// The smooth line as many short straight ones. `step` is their length.
    pub fn smooth(&self, step: f32) -> Vec<Pos2> {
        let Some(&first) = self.points.first() else {
            return Vec::new();
        };
        let mut points = vec![first];
        let mut start = first;
        for (bend, end) in self.bends() {
            let length = start.distance(bend) + bend.distance(end);
            let steps = (length / step).ceil().clamp(1.0, 64.0) as usize;
            for i in 1..=steps {
                let t = i as f32 / steps as f32;
                let (a, b) = (start + (bend - start) * t, bend + (end - bend) * t);
                points.push(a + (b - a) * t);
            }
            start = end;
        }
        points
    }

    fn commands(&self) -> String {
        let Some(first) = self.points.first() else {
            return String::new();
        };
        let [r, g, b] = self.color.map(|c| c as f32 / 255.0);
        // A marker has straight ends, a pen round ones.
        let cap = if self.marker && self.points.len() > 1 {
            0
        } else {
            1
        };
        let mut path = format!(
            "{r} {g} {b} RG {} w {cap} J 1 j {} {} m",
            self.width, first.x, first.y
        );
        if self.points.len() == 1 {
            path += &format!(" {} {} l", first.x, first.y);
        }
        let mut start = *first;
        for (bend, end) in self.bends() {
            let near = |from: Pos2| from + (bend - from) * (2.0 / 3.0);
            let (a, b) = (near(start), near(end));
            path += &format!(" {} {} {} {} {} {} c", a.x, a.y, b.x, b.y, end.x, end.y);
            start = end;
        }
        path + " S"
    }
}

/// What the commands for marks need from the PDF.
pub struct Needs<'a> {
    pub doc: &'a mut lopdf::Document,
    pub letters: &'a mut Letters,
    pub fonts: lopdf::Dictionary,
    /// The pictures, in the order in which the commands call them `P0`, `P1` and so on.
    pub photos: Vec<Arc<Photo>>,
    /// Whether the setting `M` is used, which lets the page shine through.
    pub has_marker: bool,
}

/// Makes the commands that draw a mark, in a space where y grows downwards.
pub fn commands(mark: &Mark, needs: &mut Needs) -> String {
    let frame = mark.frame();
    let to_frame = || {
        let (right, down) = (
            turned(vec2(1.0, 0.0), frame.turn),
            turned(vec2(0.0, 1.0), frame.turn),
        );
        let Pos2 { x, y } = frame.corner;
        format!("{} {} {} {} {x} {y} cm", right.x, right.y, down.x, down.y)
    };
    match mark {
        Mark::Line(line) if line.marker => {
            needs.has_marker = true;
            format!("q /M gs {} Q\n", line.commands())
        }
        Mark::Line(line) => format!("q {} Q\n", line.commands()),
        Mark::Text(text) => {
            let [r, g, b] = text.color.map(|c| c as f32 / 255.0);
            let letters = needs
                .letters
                .write(needs.doc, &text.text, text.size, &mut needs.fonts);
            format!("q {} {r} {g} {b} rg {letters} Q\n", to_frame())
        }
        Mark::Image(image) => {
            let name = needs.photos.len();
            needs.photos.push(image.photo.clone());
            let Vec2 { x: w, y: h } = image.size;
            let upright = image.photo.packed.upright();
            format!(
                "q {} {w} 0 0 {} 0 {h} cm {upright} cm /P{name} Do Q\n",
                to_frame(),
                -h
            )
        }
    }
}

/// Where the marks go on a page of a PDF.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    /// The visible part: left, bottom, right, top.
    pub edges: [f64; 4],
    /// How far the page is turned clockwise by itself.
    pub turn: i64,
}

impl Area {
    /// Width and height as they are seen.
    pub fn size(&self) -> (f64, f64) {
        let [x1, y1, x2, y2] = self.edges;
        match self.turn {
            90 | 270 => (y2 - y1, x2 - x1),
            _ => (x2 - x1, y2 - y1),
        }
    }

    /// Leads from what is seen, with y downwards, to the coordinates of the page.
    pub fn matrix(&self) -> [f64; 6] {
        let [x1, y1, x2, y2] = self.edges;
        match self.turn {
            90 => [0.0, 1.0, 1.0, 0.0, x1, y1],
            180 => [-1.0, 0.0, 0.0, 1.0, x2, y1],
            270 => [0.0, -1.0, -1.0, 0.0, x2, y2],
            _ => [1.0, 0.0, 0.0, -1.0, x1, y2],
        }
    }

    /// The edges of the box between two places, in the coordinates of the page.
    pub fn on_paper(&self, a: Pos2, b: Pos2) -> [f64; 4] {
        let m = self.matrix();
        let place = |p: Pos2| {
            let (x, y) = (p.x as f64, p.y as f64);
            (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
        };
        let ((x1, y1), (x2, y2)) = (place(a), place(b));
        [x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn text(turn: u16) -> Mark {
        Mark::Text(Text {
            text: "Hello".to_owned(),
            size: 10.0,
            color: [0; 3],
            corner: pos2(100.0, 100.0),
            turn,
        })
    }

    #[test]
    fn marks_are_found_where_they_are() {
        // The text goes to the right, down, to the left and up.
        for (turn, inside) in [(0, (5, 5)), (90, (-5, 5)), (180, (-5, -5)), (270, (5, -5))] {
            let mark = text(turn);
            for (x, y) in [(5, 5), (-5, 5), (-5, -5), (5, -5)] {
                let point = pos2(100.0 + x as f32, 100.0 + y as f32);
                assert_eq!(mark.is_at(point, 0.0), (x, y) == inside, "turn {turn}");
            }
            let end = mark.frame().at(1.0, 1.0);
            assert!(mark.is_at(end, 0.1) && !mark.is_at(end + (end - mark.frame().corner), 0.1));
        }
        let line = Mark::Line(Line {
            points: vec![pos2(0.0, 0.0), pos2(100.0, 100.0)],
            width: 4.0,
            color: [0; 3],
            marker: false,
        });
        assert!(line.is_at(pos2(50.0, 52.0), 0.0) && !line.is_at(pos2(50.0, 60.0), 0.0));
        assert!(line.is_at(pos2(50.0, 60.0), 6.0));
    }

    #[test]
    fn marks_can_be_moved_and_scaled() {
        let mut mark = text(90);
        let before = mark.frame();
        mark.scale(2.0);
        mark.shift(vec2(3.0, 4.0));
        let after = mark.frame();
        assert_eq!(after.corner, before.corner + vec2(3.0, 4.0));
        assert!((after.size - before.size * 2.0).length() < 0.01);
        mark.scale(0.0);
        assert!(matches!(mark, Mark::Text(Text { size, .. }) if size == SMALLEST));
    }

    #[test]
    fn lines_get_smooth_but_keep_their_ends() {
        let mut line = Line {
            points: vec![],
            width: 1.0,
            color: [0; 3],
            marker: false,
        };
        for (x, y) in [(0.0, 0.0), (0.1, 0.1), (10.0, 0.0), (10.0, 10.0)] {
            line.draw_to(pos2(x, y), 0.5);
        }
        assert_eq!(line.points.len(), 3);
        let smooth = line.smooth(1.0);
        assert_eq!(smooth.first(), line.points.first());
        assert_eq!(smooth.last(), line.points.last());
        // The corner is cut.
        let corner = smooth.iter().map(|p| p.distance(pos2(10.0, 0.0)));
        assert!(corner.fold(f32::MAX, f32::min) > 1.0);
        assert!(smooth.windows(2).all(|p| p[0].distance(p[1]) < 1.5));
    }
}
