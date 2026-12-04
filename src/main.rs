//! cratedig: a fast, lightweight browser for your own sample library.
//!
//! Usage: `cratedig [FOLDER...]` — folders given here are added to Places.
//! Folders can also be added by dropping them onto the window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analysis;
mod audio;
mod library;
mod store;
mod ui;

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

    let mut viewport = eframe::egui::ViewportBuilder::default()
        // The name people see; "cratedig" stays the internal name (data folder, app id).
        .with_title("Pro Elite Sample Browser")
        .with_inner_size([960.0, 640.0])
        .with_min_inner_size([260.0, 320.0])
        .with_drag_and_drop(true);
    // macOS takes the icon from the app bundle (sharper than this PNG).
    if !cfg!(target_os = "macos")
        && let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png"))
    {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        // Window size and place, kept with the rest of our data. eframe moves
        // the window back on screen if its monitor is gone.
        persist_window: true,
        persistence_path: store::data_dir().map(|d| d.join("window.ron")),
        ..Default::default()
    };
    eframe::run_native(
        "cratedig",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc, extra_places)))),
    )
}

/// Each layer may use only the layers listed for it, so the code stays a
/// stack: `ui` on top; `analysis`; `library` and `audio`; `store` at the
/// bottom. A new module gets a line here.
#[cfg(test)]
mod layers {
    const ALLOWED: [(&str, &[&str]); 5] = [
        ("store", &[]),
        ("audio", &[]),
        ("library", &["store"]),
        ("analysis", &["audio", "library", "store"]),
        ("ui", &["analysis", "audio", "library", "store"]),
    ];

    fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn modules_only_use_lower_layers() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let mut broken = Vec::new();
        for file in files {
            let rel = file
                .strip_prefix(&src)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let module = rel.split(['/', '.']).next().unwrap();
            if module == "main" {
                continue;
            }
            let (_, allowed) = ALLOWED
                .iter()
                .find(|(m, _)| *m == module)
                .unwrap_or_else(|| panic!("{rel}: add `{module}` to ALLOWED"));
            let text = std::fs::read_to_string(&file).unwrap();
            for (i, _) in text.match_indices("crate::") {
                let used: String = text[i + 7..]
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if used != module && !allowed.contains(&used.as_str()) {
                    broken.push(format!("{rel} uses crate::{used}"));
                }
            }
        }
        assert!(broken.is_empty(), "layer rule broken:\n{}", broken.join("\n"));
    }
}
