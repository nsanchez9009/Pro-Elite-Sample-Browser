//! cratedig: a fast, lightweight browser for your own sample library.
//!
//! Usage: `cratedig [FOLDER...]` — folders given here are added to Places.
//! Folders can also be added by dropping them onto the window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analysis;
mod app;
mod audio;
mod drag_out;
mod favorites;
mod library;
mod naming;
mod scan;
mod settings;
mod store;

use std::path::PathBuf;

fn main() -> eframe::Result {
    let extra_places: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        // Not `canonicalize`: on Windows it returns `\\?\` paths.
        .filter_map(|p| match std::path::absolute(&p) {
            Ok(abs) if abs.is_dir() => Some(abs),
            _ => {
                eprintln!("cratedig: not a folder, ignoring: {}", p.display());
                None
            }
        })
        .collect();

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("cratedig")
            .with_inner_size([960.0, 640.0])
            .with_min_inner_size([520.0, 320.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "cratedig",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, extra_places)))),
    )
}
