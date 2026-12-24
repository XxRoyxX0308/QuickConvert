//! The colors to choose from, and a way to mix others.

use crate::marks::Color;
use crate::sheets;
use crate::theme;
use eframe::egui::{
    self, Color32, Key, Mesh, Modifiers, Popup, PopupCloseBehavior, Pos2, Rect, Response, Role,
    Sense, Shape, Stroke, StrokeKind, Vec2, WidgetInfo, pos2, vec2,
};

pub const WHITE: Color = [255; 3];
const WIDTH: f32 = 216.0;

pub struct Palette {
    colors: &'static [(&'static str, Color)],
    /// The last color that was mixed.
    own: Option<Color>,
    /// Hue, saturation and brightness of the color that is being mixed, from 0 to 1.
    hsv: [f32; 3],
    /// The same color as text.
    code: String,
}

impl Palette {
    pub fn new(colors: &'static [(&'static str, Color)]) -> Palette {
        Palette {
            colors,
            own: None,
            hsv: [0.0; 3],
            code: String::new(),
        }
    }

    /// Shows all colors in one line. Returns whether another one was chosen.
    pub fn draw(&mut self, ui: &mut egui::Ui, color: &mut Color) -> bool {
        let before = *color;
        let is_own = self.colors.iter().all(|(_, other)| other != color);
        if is_own {
            self.own = Some(*color);
        }
        ui.horizontal(|ui| {
            let count = self.colors.len() as f32;
            let free = ui.available_width() - (count + 1.0) * theme::SWATCH;
            ui.spacing_mut().item_spacing.x = (free / count).clamp(0.0, 6.0);
            for &(name, other) in self.colors {
                if theme::swatch(ui, sheets::color(other), name, *color == other).clicked() {
                    *color = other;
                }
            }
            let button = theme::swatch(ui, theme::SHEET, "Custom color", is_own);
            draw_wheel(ui, button.rect.center(), self.own);
            if button.clicked()
                && let Some(own) = self.own
            {
                *color = own;
            }
            self.draw_mixer(ui, &button, color);
        });
        *color != before
    }

    fn draw_mixer(&mut self, ui: &egui::Ui, button: &Response, color: &mut Color) {
        let id = egui::Id::unique("color mixer");
        let ctx = ui.ctx();
        if Popup::is_id_open(ctx, id)
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            Popup::close_id(ctx, id);
        }
        let popup = Popup::from_toggle_button_response(button)
            .id(id)
            .gap(6.0)
            .frame(egui::Frame::popup(ui.style()).inner_margin(12))
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(WIDTH);
                self.mix(ui, color);
            });
        // Whoever starts to draw with the new color does not need this any longer.
        let pressed = ui.input(|i| {
            let origin = i.pointer.press_origin();
            origin.filter(|_| i.pointer.any_pressed())
        });
        if let (Some(popup), Some(at)) = (popup, pressed)
            && !popup.response.rect.contains(at)
            && !button.rect.contains(at)
        {
            Popup::close_id(ctx, id);
        }
    }

    fn mix(&mut self, ui: &mut egui::Ui, color: &mut Color) {
        if from_hsv(self.hsv) != *color || self.code.is_empty() {
            self.hsv = to_hsv(*color, self.hsv);
            self.code = to_code(*color);
        }
        let [hue, saturation, brightness] = &mut self.hsv;
        let (square, at) = area(ui, 132.0, "Shade");
        if let Some(at) = at {
            (*saturation, *brightness) = (at.x, 1.0 - at.y);
        }
        let (strip, along) = area(ui, 20.0, "Hue");
        if let Some(at) = along {
            *hue = at.x;
            // On black, white and gray, nobody could see that something happens.
            if *saturation < 0.1 || *brightness < 0.2 {
                (*saturation, *brightness) = (0.8, 0.8);
            }
        }
        if at.is_some() || along.is_some() {
            *color = from_hsv(self.hsv);
            self.code = to_code(*color);
        }

        let [hue, saturation, brightness] = self.hsv;
        let painter = ui.painter();
        let full = sheets::color(from_hsv([hue, 1.0, 1.0]));
        let (white, black) = (Color32::WHITE, Color32::BLACK);
        painter.add(fade(square, [white, full, white, full]));
        let clear = Color32::TRANSPARENT;
        painter.add(fade(square, [clear, clear, black, black]));
        for i in 0..6 {
            let end = |i: i32| i as f32 / 6.0;
            let color = |i: i32| sheets::color(from_hsv([end(i), 1.0, 1.0]));
            let x = |i: i32| strip.left() + end(i) * strip.width();
            let part = Rect::from_x_y_ranges(x(i)..=x(i + 1), strip.y_range());
            let (a, b) = (color(i), color(i + 1));
            painter.add(fade(part, [a, b, a, b]));
        }
        for rect in [square, strip] {
            let edge = Stroke::new(1.0, theme::LINE);
            painter.rect_stroke(rect, 0, edge, StrokeKind::Outside);
        }
        let handle = |at: Pos2, color: Color32| {
            painter.circle(at, 8.0, color, Stroke::new(3.5, theme::INK));
            painter.circle_stroke(at, 8.0, Stroke::new(2.0, theme::SHEET));
        };
        let place = square.min + vec2(saturation, 1.0 - brightness) * square.size();
        handle(place, sheets::color(*color));
        handle(
            pos2(strip.left() + hue * strip.width(), strip.center().y),
            full,
        );

        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
            let edge = Stroke::new(1.0, theme::LINE);
            let fill = sheets::color(*color);
            ui.painter().rect(rect, 6, fill, edge, StrokeKind::Inside);
            let field = ui.add(theme::text_field(&mut self.code, "#1E40C8"));
            field.widget_info(|| {
                let mut info = WidgetInfo::new(Role::TextInput);
                info.label = Some("Color code".to_owned());
                info
            });
            if field.changed()
                && let Some(new) = from_code(&self.code)
            {
                *color = new;
                self.hsv = to_hsv(new, self.hsv);
            }
            if field.lost_focus() {
                self.code = to_code(*color);
            }
        });
    }
}

/// Something to press or drag on. Also returns where that is, from 0 to 1 in both directions.
fn area(ui: &mut egui::Ui, height: f32, name: &str) -> (Rect, Option<Vec2>) {
    let (rect, response) = ui.allocate_exact_size(vec2(WIDTH, height), Sense::DRAG);
    response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, name));
    let place = |at: Pos2| ((at - rect.min) / rect.size()).clamp(Vec2::ZERO, Vec2::splat(1.0));
    (rect, response.interact_pointer_pos().map(place))
}

/// Goes from one color to the next. The corners are left top, right top, left bottom, right bottom.
fn fade(rect: Rect, colors: [Color32; 4]) -> Shape {
    let mut mesh = Mesh::default();
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.left_bottom(),
        rect.right_bottom(),
    ];
    for (corner, color) in corners.into_iter().zip(colors) {
        mesh.colored_vertex(corner, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    Shape::mesh(mesh)
}

/// All hues in a circle, with the color that was mixed in the middle.
fn draw_wheel(ui: &egui::Ui, middle: Pos2, own: Option<Color>) {
    const PARTS: u32 = 36;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(middle, Color32::WHITE);
    for i in 0..PARTS {
        let turn = i as f32 / PARTS as f32;
        let color = sheets::color(from_hsv([turn, 1.0, 1.0]));
        let out = Vec2::angled(turn * std::f32::consts::TAU) * 10.5;
        mesh.colored_vertex(middle + out, color);
        mesh.add_triangle(0, i + 1, (i + 1) % PARTS + 1);
    }
    ui.painter().add(Shape::mesh(mesh));
    if let Some(own) = own {
        let edge = Stroke::new(1.5, theme::SHEET);
        ui.painter().circle(middle, 7.0, sheets::color(own), edge);
    }
}

fn from_hsv([hue, saturation, brightness]: [f32; 3]) -> Color {
    [5.0, 3.0, 1.0].map(|start| {
        let k = (start + hue * 6.0) % 6.0;
        let missing = saturation * k.min(4.0 - k).clamp(0.0, 1.0);
        (brightness * (1.0 - missing) * 255.0).round() as u8
    })
}

/// Gray has no hue, and black has no saturation either. Then they stay as they were.
fn to_hsv(color: Color, before: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = color.map(|part| part as f32 / 255.0);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let range = most - least;
    let [mut hue, mut saturation, _] = before;
    if range > 0.0 {
        let sixths = if most == r {
            ((g - b) / range).rem_euclid(6.0)
        } else if most == g {
            (b - r) / range + 2.0
        } else {
            (r - g) / range + 4.0
        };
        hue = sixths / 6.0;
    }
    if most > 0.0 {
        saturation = range / most;
    }
    [hue, saturation, most]
}

fn to_code([r, g, b]: Color) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn from_code(code: &str) -> Option<Color> {
    let code = code.trim();
    let code = code.strip_prefix('#').unwrap_or(code);
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let number = u32::from_str_radix(code, 16).ok()?;
    let [_, r, g, b] = number.to_be_bytes();
    Some([r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_stay_the_same_when_they_are_taken_apart() {
        let parts = || (0..=255).step_by(5);
        for (r, g, b) in parts().flat_map(|r| {
            parts().flat_map(move |g| parts().map(move |b| (r as u8, g as u8, b as u8)))
        }) {
            let color = [r, g, b];
            assert_eq!(from_hsv(to_hsv(color, [0.3, 0.6, 0.9])), color);
            assert_eq!(from_code(&to_code(color)), Some(color));
        }
        // Black does not forget which color it was made of.
        assert_eq!(to_hsv([0; 3], [0.3, 0.6, 0.9]), [0.3, 0.6, 0.0]);
        assert_eq!(from_code(" 1e40c8 "), Some([30, 64, 200]));
        for wrong in ["", "#12345", "#1234567", "+12345", "#12345g"] {
            assert_eq!(from_code(wrong), None, "{wrong}");
        }
    }
}
