//! Colors, fonts and small building blocks of the window.
//! The look comes from carbon copy forms: violet ink on white, pink and yellow sheets.
//! Pink always means PDF, and yellow always means picture.

use crate::letters;
use crate::render::windows_font;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Margin, Response, Role, Sense, Stroke,
    StrokeKind, TextStyle, Vec2, WidgetInfo, pos2, vec2,
};
use std::sync::Arc;

pub const DESK: Color32 = Color32::from_rgb(0xE8, 0xE9, 0xEE);
pub const SHEET: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
pub const PRESSED: Color32 = Color32::from_rgb(0xDC, 0xDD, 0xE6);
pub const LINE: Color32 = Color32::from_rgb(0xCB, 0xCC, 0xD8);
pub const INK: Color32 = Color32::from_rgb(0x20, 0x1E, 0x42);
pub const INK_SOFT: Color32 = Color32::from_rgb(0x58, 0x56, 0x74);

pub const CARBON: Color32 = Color32::from_rgb(0x34, 0x2E, 0x8C);
pub const CARBON_HOVER: Color32 = Color32::from_rgb(0x46, 0x3F, 0xAB);
pub const CARBON_WASH: Color32 = Color32::from_rgb(0xEF, 0xEE, 0xFA);

pub const PINK: Color32 = Color32::from_rgb(0xF9, 0xC6, 0xD0);
pub const PINK_EDGE: Color32 = Color32::from_rgb(0xD9, 0x86, 0x99);
pub const PINK_INK: Color32 = Color32::from_rgb(0x8C, 0x22, 0x40);
pub const YELLOW: Color32 = Color32::from_rgb(0xFC, 0xE5, 0x8B);
pub const YELLOW_EDGE: Color32 = Color32::from_rgb(0xD2, 0xAE, 0x35);
pub const YELLOW_INK: Color32 = Color32::from_rgb(0x69, 0x50, 0x00);

pub const ALERT: Color32 = Color32::from_rgb(0xA8, 0x21, 0x1B);
pub const ALERT_FILL: Color32 = Color32::from_rgb(0xFC, 0xE6, 0xE3);
pub const GOOD: Color32 = Color32::from_rgb(0x1C, 0x6E, 0x4A);

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

/// For text that is put on pages. Has exactly the fonts that also go into the PDF.
pub fn on_page(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("page".into()))
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Light);
    // Also makes the title bar of the window light.
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Light));
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, regular(13.0)),
            (TextStyle::Body, regular(15.0)),
            (TextStyle::Button, regular(15.0)),
            (TextStyle::Heading, bold(20.0)),
            (TextStyle::Monospace, FontId::monospace(14.0)),
        ]
        .into();
        style.interaction.selectable_labels = false;
        style.interaction.tooltip_delay = 0.35;
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size.y = 34.0;

        let v = &mut style.visuals;
        v.panel_fill = DESK;
        v.window_fill = SHEET;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.extreme_bg_color = SHEET;
        v.override_text_color = None;
        v.selection.bg_fill = Color32::from_rgb(0xC9, 0xC6, 0xF0);
        v.selection.stroke = Stroke::new(1.5, CARBON);
        v.hyperlink_color = CARBON;
        v.disabled_alpha = 0.45;

        let set = |w: &mut egui::style::WidgetVisuals, fill: Color32, edge: Color32| {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, edge);
            w.fg_stroke = Stroke::new(1.5, INK);
            w.corner_radius = CornerRadius::same(6);
            w.expansion = 0.0;
        };
        set(&mut v.widgets.noninteractive, DESK, LINE);
        set(&mut v.widgets.inactive, SHEET, LINE);
        set(&mut v.widgets.hovered, CARBON_WASH, CARBON);
        set(&mut v.widgets.active, PRESSED, CARBON);
        set(&mut v.widgets.open, SHEET, CARBON);
    });
}

/// Windows fonts: Segoe UI for Latin letters, and one each for Chinese, Japanese and Korean,
/// since file names can contain them.
fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let mut load = |files: &[&'static str]| -> Vec<String> {
        let mut names = Vec::new();
        for &file in files {
            if let Some(bytes) = windows_font(file) {
                let data = egui::FontData::from_static(bytes);
                fonts.font_data.insert(file.to_owned(), Arc::new(data));
                names.push(file.to_owned());
            }
        }
        names
    };
    let regular = load(&["segoeui.ttf", "msjh.ttc", "YuGothR.ttc", "malgun.ttf"]);
    let bold = load(&["seguisb.ttf", "msjhbd.ttc", "YuGothR.ttc", "malgun.ttf"]);
    let on_page = load(&letters::FONTS.map(|(file, _)| file));
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let icons = "phosphor".to_owned();
    for (family, names) in [
        (FontFamily::Proportional, regular),
        (FontFamily::Name("bold".into()), bold),
    ] {
        let list = names
            .into_iter()
            .chain([icons.clone()])
            .chain(fallback.clone())
            .collect();
        fonts.families.insert(family, list);
    }
    let page = FontFamily::Name("page".into());
    fonts.families.insert(page, on_page);
    fonts
}

pub fn text_field<'a>(text: &'a mut String, hint: &'static str) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(text)
        .hint_text(hint)
        .margin(Margin::symmetric(10, 7))
        .desired_width(f32::INFINITY)
}

/// The one button on screen that matters most.
pub fn primary_button(ui: &mut egui::Ui, text: &str, size: Vec2) -> Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for (w, fill) in [
            (&mut widgets.inactive, CARBON),
            (&mut widgets.hovered, CARBON_HOVER),
            (&mut widgets.active, INK),
        ] {
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, fill);
            w.fg_stroke = Stroke::new(1.5, SHEET);
        }
        let text = egui::RichText::new(text).font(bold(16.0));
        let response = ui.add_sized(size, egui::Button::new(text));
        focus_ring(ui, &response);
        response
    })
    .inner
}

pub fn button(ui: &mut egui::Ui, text: &str) -> Response {
    let response = ui.add(egui::Button::new(text).min_size(vec2(0.0, 34.0)));
    focus_ring(ui, &response);
    response
}

/// Buttons that belong together, one of which is chosen. Used to switch between two views.
pub fn tabs<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, tabs: &[(T, &str, &str)]) {
    egui::Frame::new()
        .fill(DESK)
        .corner_radius(8)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for &(tab, icon, name) in tabs {
                let chosen = *value == tab;
                let text = format!("{icon}  {name}");
                let color = if chosen { CARBON } else { INK_SOFT };
                let text = ui.painter().layout_no_wrap(text, bold(14.5), color);
                let size = vec2(text.size().x + 28.0, 30.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                response
                    .widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, name));
                if chosen {
                    let stroke = Stroke::new(1.0, LINE);
                    ui.painter()
                        .rect(rect, 6, SHEET, stroke, StrokeKind::Inside);
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, 6, PRESSED);
                }
                let place = rect.center() - text.size() / 2.0;
                ui.painter().galley(place, text, color);
                focus_ring(ui, &response);
                if response.clicked() {
                    *value = tab;
                }
            }
        });
}

/// A big button with a picture above its name, for things to work with.
pub fn tile(ui: &mut egui::Ui, size: Vec2, icon: &str, name: &str, chosen: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, name));
    let (fill, stroke) = if chosen {
        (CARBON_WASH, Stroke::new(2.0, CARBON))
    } else if response.hovered() {
        (CARBON_WASH, Stroke::new(1.0, CARBON))
    } else {
        (SHEET, Stroke::new(1.0, LINE))
    };
    let color = if chosen { CARBON } else { INK };
    let painter = ui.painter();
    painter.rect(rect, 8, fill, stroke, StrokeKind::Inside);
    let place = pos2(rect.center().x, rect.top() + size.y * 0.37);
    painter.text(place, Align2::CENTER_CENTER, icon, regular(21.0), color);
    let place = pos2(rect.center().x, rect.bottom() - 14.0);
    painter.text(place, Align2::CENTER_CENTER, name, regular(13.0), color);
    focus_ring(ui, &response);
    response
}

pub const SWATCH: f32 = 32.0;

/// A round spot of color to choose.
pub fn swatch(ui: &mut egui::Ui, color: Color32, name: &str, chosen: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(SWATCH), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, name));
    let painter = ui.painter();
    painter.circle(rect.center(), 11.0, color, Stroke::new(1.0, INK_SOFT));
    if chosen || response.hovered() {
        let stroke = Stroke::new(if chosen { 2.5 } else { 1.0 }, CARBON);
        painter.circle_stroke(rect.center(), 14.5, stroke);
    }
    focus_ring(ui, &response);
    response.on_hover_text(name)
}

/// A small square button with a picture instead of words.
pub fn icon_button(ui: &mut egui::Ui, icon: &str, name: &str) -> Response {
    let (_, rect) = ui.allocate_space(Vec2::splat(30.0));
    icon_button_at(ui, rect, icon, name)
}

/// The same in a certain place. The name has to be a different one for every button.
pub fn icon_button_at(ui: &mut egui::Ui, rect: egui::Rect, icon: &str, name: &str) -> Response {
    let response = ui.interact(rect, ui.scope_id().with(name), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    if response.hovered() {
        ui.painter().rect_filled(rect, 6, CARBON_WASH);
    }
    let color = if response.hovered() { CARBON } else { INK_SOFT };
    let size = regular(rect.height() * 0.6);
    let painter = ui.painter();
    painter.text(rect.center(), Align2::CENTER_CENTER, icon, size, color);
    focus_ring(ui, &response);
    response.on_hover_text(name)
}

/// Shows people who use the keyboard where they are.
pub fn focus_ring(ui: &egui::Ui, response: &Response) {
    if response.has_focus() {
        let rect = response.rect.expand(2.0);
        ui.painter()
            .rect_stroke(rect, 8, Stroke::new(2.0, CARBON_HOVER), StrokeKind::Outside);
    }
}

/// One of several options, with a line that explains it.
pub fn choice(ui: &mut egui::Ui, chosen: bool, title: &str, about: &str) -> Response {
    let width = ui.available_width();
    let text_width = width - 50.0;
    let title_text = ui
        .painter()
        .layout(title.to_owned(), bold(15.0), INK, text_width);
    let about_text = ui
        .painter()
        .layout(about.to_owned(), regular(13.0), INK_SOFT, text_width);
    let height = title_text.size().y + about_text.size().y + 20.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, chosen, title));

    let edge = if chosen || response.hovered() {
        CARBON
    } else {
        LINE
    };
    let stroke = Stroke::new(if chosen { 2.0 } else { 1.0 }, edge);
    let fill = if chosen { CARBON_WASH } else { SHEET };
    let painter = ui.painter();
    painter.rect(rect, 8, fill, stroke, StrokeKind::Inside);
    let dot = pos2(
        rect.left() + 21.0,
        rect.top() + 10.0 + title_text.size().y / 2.0,
    );
    painter.circle(
        dot,
        7.0,
        SHEET,
        Stroke::new(1.5, if chosen { CARBON } else { INK_SOFT }),
    );
    if chosen {
        painter.circle_filled(dot, 4.0, CARBON);
    }
    let text = pos2(rect.left() + 38.0, rect.top() + 9.0);
    let below = text + vec2(0.0, title_text.size().y + 1.0);
    painter.galley(text, title_text, INK);
    painter.galley(below, about_text, INK_SOFT);
    focus_ring(ui, &response);
    response
}

/// A message that something is wrong.
pub fn alert(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(ALERT_FILL)
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.label(
                    egui::RichText::new(egui_phosphor::regular::WARNING)
                        .color(ALERT)
                        .size(17.0),
                );
                ui.add(egui::Label::new(egui::RichText::new(text).color(ALERT)).wrap());
            });
        });
}

pub fn soft(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).color(INK_SOFT)
}

pub fn strong(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).font(bold(15.0)).color(INK)
}
