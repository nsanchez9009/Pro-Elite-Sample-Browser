//! Dragging a file out of the window into another app (FL Studio, Finder, ...).
//!
//! egui only handles drags inside its own window, so this hands the drag to
//! the OS. Supported on macOS and Windows; elsewhere it reports that it can't.

use std::path::PathBuf;

use raw_window_handle::HasWindowHandle;

/// Small icon shown under the cursor while dragging.
#[cfg(any(target_os = "macos", target_os = "windows"))]
const ICON_PNG: &[u8] = include_bytes!("../../assets/drag-icon.png");

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn start(window: &impl HasWindowHandle, file: PathBuf) -> Result<(), String> {
    drag::start_drag(
        window,
        drag::DragItem::Files(vec![file]),
        drag::Image::Raw(ICON_PNG.to_vec()),
        |_result, _cursor| {},
        drag::Options::default(),
    )
    .map_err(|e| e.to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn start(_window: &impl HasWindowHandle, _file: PathBuf) -> Result<(), String> {
    Err("dragging into other apps isn't supported on this system yet".into())
}
