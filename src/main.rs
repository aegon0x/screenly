#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod hosts;
mod screens;
mod theme;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default();
    if let Some(([width, height], rgba)) = theme::logo_rgba() {
        viewport = viewport.with_icon(egui::IconData { rgba, width, height });
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title(config::APP_NAME)
            .with_inner_size([1120.0, 740.0])
            .with_min_inner_size([860.0, 580.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        config::APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
