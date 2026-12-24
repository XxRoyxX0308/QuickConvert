// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use quickconvert::{app::QuickConvert, drawings};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("QuickConvert")
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([940.0, 600.0])
            .with_icon(drawings::icon(64)),
        ..Default::default()
    };
    eframe::run_native(
        "QuickConvert",
        options,
        Box::new(|cc| Ok(Box::new(QuickConvert::new(&cc.egui_ctx)))),
    )
}
