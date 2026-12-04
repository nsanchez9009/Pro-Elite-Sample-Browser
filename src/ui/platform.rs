//! Per-OS wording and the system file manager.

use std::path::Path;

#[cfg(target_os = "macos")]
pub(super) const SEARCH_HINT: &str = "Search (Cmd+F)";
#[cfg(not(target_os = "macos"))]
pub(super) const SEARCH_HINT: &str = "Search (Ctrl+F)";

#[cfg(target_os = "macos")]
pub(super) const MULTI_HINT: &str = "Cmd-click to pick several";
#[cfg(not(target_os = "macos"))]
pub(super) const MULTI_HINT: &str = "Ctrl-click to pick several";

#[cfg(target_os = "macos")]
pub(super) const REVEAL_LABEL: &str = "Show in Finder";
#[cfg(target_os = "windows")]
pub(super) const REVEAL_LABEL: &str = "Show in Explorer";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(super) const REVEAL_LABEL: &str = "Open Containing Folder";

/// Shows the file in the system file manager.
pub(super) fn reveal(path: &Path) -> std::io::Result<()> {
    use std::process::Command;
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg("-R").arg(path);
        c
    };
    // Explorer parses its own command line: the path must be quoted after
    // the comma, which std's argument quoting doesn't do.
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("explorer");
        c.raw_arg(format!("/select,\"{}\"", path.display()));
        c
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    cmd.spawn().map(drop)
}
