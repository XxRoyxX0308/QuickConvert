// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use convertdesk::{app::ConvertDesk, drawings};
use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ConvertDesk")
            .with_inner_size([1040.0, 720.0])
            .with_min_inner_size([860.0, 600.0])
            .with_icon(drawings::icon(64)),
        ..Default::default()
    };
    eframe::run_native(
        "ConvertDesk",
        options,
        Box::new(|cc| Ok(Box::new(ConvertDesk::new(&cc.egui_ctx)))),
    )
}
