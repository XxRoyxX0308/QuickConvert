//! The little pictures that show what a tool does, and the icon of the app.

use crate::theme::{self, regular};
use crate::tool::{Kind, Tool};
use eframe::egui::{
    self, Align2, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use egui_phosphor::regular as icons;

/// A sheet of paper with a folded corner. Its height is `size`.
struct Sheet {
    kind: Kind,
    size: f32,
    label: &'static str,
}

const fn pdf(size: f32) -> Sheet {
    Sheet {
        kind: Kind::Pdf,
        size,
        label: "PDF",
    }
}

const fn picture(size: f32, label: &'static str) -> Sheet {
    Sheet {
        kind: Kind::Image,
        size,
        label,
    }
}

impl Sheet {
    fn draw(&self, painter: &Painter, center: Pos2, strength: f32) {
        let (fill, edge, ink) = match self.kind {
            Kind::Pdf => (theme::PINK, theme::PINK_EDGE, theme::PINK_INK),
            Kind::Image => (theme::YELLOW, theme::YELLOW_EDGE, theme::YELLOW_INK),
        };
        let [fill, edge, ink] = [fill, edge, ink].map(|c| theme::SHEET.lerp_to_gamma(c, strength));
        let h = self.size;
        let rect = Rect::from_center_size(center, vec2(h * 0.76, h));
        let fold = h * 0.2;
        let stroke = Stroke::new(1.2, edge);
        let corner = rect.right_top();
        let (a, b) = (corner - vec2(fold, 0.0), corner + vec2(0.0, fold));
        let outline = vec![
            rect.left_top(),
            a,
            b,
            rect.right_bottom(),
            rect.left_bottom(),
        ];
        painter.add(Shape::convex_polygon(outline, fill, stroke));
        let flap = vec![a, b, corner + vec2(-fold, fold)];
        painter.add(Shape::convex_polygon(
            flap,
            fill.lerp_to_gamma(edge, 0.45),
            stroke,
        ));

        let inner = rect.shrink(h * 0.12);
        match self.kind {
            Kind::Pdf => {
                let line = Stroke::new(h * 0.03, edge);
                for (row, end) in [(0.12, 0.5), (0.27, 1.0), (0.42, 1.0)] {
                    let y = inner.top() + inner.height() * row;
                    painter.hline(inner.left()..=inner.left() + inner.width() * end, y, line);
                }
            }
            Kind::Image => {
                let at = |x: f32, y: f32| inner.min + inner.size() * vec2(x, y);
                painter.circle_filled(at(0.2, 0.14), h * 0.055, ink);
                for hill in [
                    [(0.0, 0.58), (0.36, 0.24), (0.72, 0.58)],
                    [(0.42, 0.58), (0.72, 0.32), (1.0, 0.58)],
                ] {
                    let hill = hill.map(|(x, y)| at(x, y)).to_vec();
                    painter.add(Shape::convex_polygon(hill, edge, Stroke::NONE));
                }
            }
        }
        let place = pos2(rect.center().x, rect.bottom() - h * 0.17);
        painter.text(
            place,
            Align2::CENTER_CENTER,
            self.label,
            theme::bold(h * 0.19),
            ink,
        );
    }
}

/// Shows what goes in and what comes out. Is 230 x 100 points big, times `scale`.
pub fn scene(painter: &Painter, tool: Tool, center: Pos2, scale: f32, strength: f32) {
    let place = |sheet: Sheet, x: f32, y: f32| {
        let size = sheet.size * scale;
        Sheet { size, ..sheet }.draw(painter, center + vec2(x, y) * scale, strength);
    };
    let ink = theme::SHEET.lerp_to_gamma(theme::CARBON, strength);
    let badge = |icon: &str, x: f32, y: f32| {
        let center = center + vec2(x, y) * scale;
        painter.circle(
            center,
            17.0 * scale,
            ink,
            Stroke::new(3.0 * scale, theme::SHEET),
        );
        let font = regular(20.0 * scale);
        painter.text(center, Align2::CENTER_CENTER, icon, font, theme::SHEET);
    };
    match tool {
        Tool::Merge => {
            place(pdf(60.0), -88.0, -12.0);
            place(picture(60.0, "JPG"), -70.0, 0.0);
            place(pdf(60.0), -52.0, 12.0);
            place(pdf(84.0), 70.0, 0.0);
        }
        Tool::Edit => {
            place(pdf(66.0), -88.0, -8.0);
            place(picture(66.0, "JPG"), -58.0, 8.0);
            place(pdf(88.0), 66.0, 0.0);
            badge(icons::PENCIL_SIMPLE, 94.0, 30.0);
        }
        Tool::Split => {
            place(pdf(84.0), -70.0, 0.0);
            place(pdf(52.0), 46.0, -18.0);
            place(pdf(52.0), 94.0, -18.0);
            place(pdf(52.0), 70.0, 18.0);
        }
        Tool::Compress => {
            place(pdf(92.0), -66.0, 0.0);
            place(pdf(50.0), 60.0, 0.0);
        }
        Tool::Unlock => {
            place(pdf(84.0), -68.0, 0.0);
            badge(icons::LOCK_SIMPLE, -40.0, 28.0);
            place(pdf(84.0), 64.0, 0.0);
            badge(icons::LOCK_SIMPLE_OPEN, 92.0, 28.0);
        }
        Tool::PdfToImages => {
            place(pdf(84.0), -66.0, 0.0);
            place(picture(66.0, "JPG"), 56.0, -8.0);
            place(picture(66.0, "JPG"), 82.0, 8.0);
        }
        Tool::ImagesToPdf => {
            place(picture(66.0, "JPG"), -82.0, -8.0);
            place(picture(66.0, "JPG"), -56.0, 8.0);
            place(pdf(84.0), 66.0, 0.0);
        }
        Tool::ConvertImages => {
            place(picture(76.0, "WebP"), -64.0, 0.0);
            place(picture(76.0, "JPG"), 64.0, 0.0);
        }
    }
    let at = |x: f32, y: f32| center + vec2(x, y) * scale;
    let stroke = Stroke::new(2.5 * scale, ink);
    painter.line_segment([at(-13.0, 0.0), at(15.0, 0.0)], stroke);
    painter.line(vec![at(8.0, -7.0), at(15.0, 0.0), at(8.0, 7.0)], stroke);
}

/// A small symbol for a tool, on the color of what goes in and of what comes out.
pub fn symbol(painter: &Painter, tool: Tool, center: Pos2, strength: f32) {
    let (pink, yellow) = (
        (theme::PINK, theme::PINK_EDGE),
        (theme::YELLOW, theme::YELLOW_EDGE),
    );
    let (icon, from, to) = match tool {
        Tool::Edit => (icons::PENCIL_SIMPLE, pink, pink),
        Tool::Merge => (icons::STACK_PLUS, pink, pink),
        Tool::Split => (icons::SCISSORS, pink, pink),
        Tool::Compress => (icons::ARROWS_IN, pink, pink),
        Tool::Unlock => (icons::LOCK_SIMPLE_OPEN, pink, pink),
        Tool::PdfToImages => (icons::IMAGES, pink, yellow),
        Tool::ImagesToPdf => (icons::FILES, yellow, pink),
        Tool::ConvertImages => (icons::ARROWS_LEFT_RIGHT, yellow, yellow),
    };
    let soft = |c: Color32| theme::SHEET.lerp_to_gamma(c, strength);
    let rect = Rect::from_center_size(center, Vec2::splat(46.0));
    painter.rect_filled(rect, 10, soft(from.0));
    // The right half has the color of what comes out.
    let right = rect.with_min_x(center.x);
    let half = painter.with_clip_rect(painter.clip_rect().intersect(right));
    half.rect_filled(rect, 10, soft(to.0));
    for (painter, edge) in [(painter, from.1), (&half, to.1)] {
        let edge = Stroke::new(1.2, soft(edge));
        painter.rect_stroke(rect, 10, edge, StrokeKind::Inside);
    }
    let font = regular(24.0);
    painter.text(
        center,
        Align2::CENTER_CENTER,
        icon,
        font,
        soft(theme::CARBON),
    );
}

/// A page that someone worked on: a marked line, a picture and a signature. Its height is `h`.
pub fn worked_page(painter: &Painter, center: Pos2, h: f32) {
    // Two more pages show below it.
    for (x, y, fill, edge) in [
        (0.11, 0.05, theme::YELLOW, theme::YELLOW_EDGE),
        (0.055, 0.025, theme::PINK, theme::PINK_EDGE),
    ] {
        let rect = Rect::from_center_size(center + vec2(x, y) * h, vec2(h * 0.74, h));
        painter.rect(rect, 3, fill, Stroke::new(1.2, edge), StrokeKind::Inside);
    }
    let rect = Rect::from_center_size(center, vec2(h * 0.74, h));
    let stroke = Stroke::new(1.2, theme::PINK_EDGE);
    painter.rect(rect, 3, theme::SHEET, stroke, StrokeKind::Inside);
    let at = |x: f32, y: f32| rect.min + rect.size() * vec2(x, y);

    let marked = Rect::from_min_max(at(0.09, 0.275), at(0.66, 0.345));
    painter.rect_filled(marked, 0, theme::YELLOW);
    let line = |y: f32, end: f32, width: f32, color: Color32| {
        painter.line_segment([at(0.12, y), at(end, y)], Stroke::new(h * width, color));
    };
    line(0.13, 0.52, 0.032, theme::INK);
    for (y, end) in [(0.24, 0.88), (0.31, 0.62), (0.38, 0.88), (0.45, 0.4)] {
        line(
            y,
            end,
            0.014,
            theme::LINE.lerp_to_gamma(theme::INK_SOFT, 0.35),
        );
    }
    let photo = Rect::from_min_max(at(0.12, 0.53), at(0.52, 0.74));
    let edge = Stroke::new(1.0, theme::YELLOW_EDGE);
    painter.rect(photo, 2, theme::YELLOW, edge, StrokeKind::Inside);
    let in_photo = |x: f32, y: f32| photo.min + photo.size() * vec2(x, y);
    painter.circle_filled(in_photo(0.75, 0.3), h * 0.018, theme::YELLOW_INK);
    let hill = vec![
        in_photo(0.08, 0.92),
        in_photo(0.42, 0.35),
        in_photo(0.78, 0.92),
    ];
    painter.add(Shape::convex_polygon(
        hill,
        theme::YELLOW_EDGE,
        Stroke::NONE,
    ));

    // A signature, drawn by hand.
    let points = [
        (0.52, 0.88),
        (0.57, 0.78),
        (0.6, 0.8),
        (0.58, 0.9),
        (0.63, 0.84),
        (0.66, 0.88),
        (0.7, 0.83),
        (0.72, 0.88),
        (0.77, 0.82),
        (0.79, 0.88),
        (0.9, 0.84),
    ];
    let signature = crate::marks::Line {
        points: points.map(|(x, y)| at(x, y)).to_vec(),
        width: h * 0.012,
        color: [0; 3],
        marker: false,
    };
    let stroke = Stroke::new(h * 0.012, theme::CARBON);
    painter.add(Shape::line(signature.smooth(1.5), stroke));
    let pen = regular(h * 0.17);
    painter.text(
        at(0.9, 0.84),
        Align2::LEFT_BOTTOM,
        icons::PENCIL_SIMPLE_LINE,
        pen,
        theme::CARBON,
    );
}

/// A dashed frame that files can be dropped into.
pub fn drop_frame(painter: &Painter, rect: Rect, color: Color32) {
    let [a, b, c, d] = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    painter.extend(Shape::dashed_line(
        &[a, b, c, d, a],
        Stroke::new(2.0, color),
        9.0,
        7.0,
    ));
}

/// A small preview, or a sheet with the file type while there is none.
pub fn thumbnail(ui: &egui::Ui, rect: Rect, kind: Kind, texture: Option<&egui::TextureHandle>) {
    let Some(texture) = texture else {
        let sheet = match kind {
            Kind::Pdf => pdf(rect.height()),
            Kind::Image => picture(rect.height(), ""),
        };
        sheet.draw(ui.painter(), rect.center(), 0.45);
        return;
    };
    let size = texture.resolution_vec2();
    let size = size * (rect.width() / size.x).min(rect.height() / size.y);
    let place = Rect::from_center_size(rect.center(), size);
    egui::Image::new(texture).paint_at(ui, place);
    ui.painter()
        .rect_stroke(place, 0, Stroke::new(1.0, theme::LINE), StrokeKind::Outside);
}

/// The icon: a pink sheet that turns into a yellow one.
pub fn icon(size: u32) -> egui::IconData {
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    let pixel = 1.0 / size as f32;
    let cover = |inside: f32| (inside / pixel + 0.5).clamp(0.0, 1.0);
    // Distance to the edge of a box, positive inside.
    let inside = |p: Vec2, center: Vec2, half: Vec2, corner: f32| {
        let q = (p - center).abs() - half + Vec2::splat(corner);
        corner - q.max(Vec2::ZERO).length() - q.x.max(q.y).min(0.0)
    };
    for y in 0..size {
        for x in 0..size {
            // Position in units of the icon, with its center at zero.
            let p = (vec2(x as f32, y as f32) + Vec2::splat(0.5)) * pixel - Vec2::splat(0.5);
            let alpha = cover(inside(p, Vec2::ZERO, Vec2::splat(0.5), 0.2));
            let mut color = theme::CARBON;
            let mut sheet = |center: Vec2, fill: Color32, edge: Color32| {
                let half = vec2(0.19, 0.25);
                let q = p - center;
                // The upper right corner is folded.
                let fold = 0.13;
                let cut = (half.x + half.y - fold - (q.x - q.y)) / std::f32::consts::SQRT_2;
                let paper = inside(p, center, half, 0.03).min(cut);
                color = color.lerp_to_gamma(theme::CARBON, cover(paper + 0.035));
                color = color.lerp_to_gamma(fill, cover(paper));
                let flap = (half.x - fold - q.x).max(q.y + half.y - fold);
                color = color.lerp_to_gamma(edge, cover(paper.min(-flap)));
            };
            sheet(vec2(-0.11, -0.09), theme::PINK, theme::PINK_EDGE);
            sheet(vec2(0.11, 0.09), theme::YELLOW, theme::YELLOW_EDGE);
            rgba.extend([
                color.r(),
                color.g(),
                color.b(),
                (alpha * 255.0).round() as u8,
            ]);
        }
    }
    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

/// A round check mark.
pub fn check(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    painter.circle_filled(center, radius, color);
    let icon = icons::CHECK;
    painter.text(
        center,
        Align2::CENTER_CENTER,
        icon,
        regular(radius * 1.25),
        theme::SHEET,
    );
}
