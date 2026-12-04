//! Where cratedig keeps its files, and writing them safely.

pub mod binary;
pub mod favorites;
pub mod settings;

use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// `~/Library/Application Support/cratedig` on macOS, `%APPDATA%\cratedig`
/// on Windows, `$XDG_DATA_HOME/cratedig` (or `~/.local/share/cratedig`) elsewhere.
pub fn data_dir() -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library/Application Support"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home().map(|h| h.join(".local/share")))
    };
    base.map(|b| b.join("cratedig"))
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// Writes `bytes` to a temporary file next to `path` and renames it over
/// `path`, so a crash never leaves a half-written file behind.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// The folders shown under "Places", one absolute path per line.
pub fn load_places(file: &Path) -> io::Result<Vec<PathBuf>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(PathBuf::from)
            .collect()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub fn save_places(file: &Path, places: &[PathBuf]) -> io::Result<()> {
    let text: String = places
        .iter()
        .filter_map(|p| p.to_str())
        .map(|p| format!("{p}\n"))
        .collect();
    write_atomic(file, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_round_trip() {
        let dir = std::env::temp_dir().join(format!("cratedig-store-{}", std::process::id()));
        let file = dir.join("places.txt");
        let places = vec![
            PathBuf::from("/Volumes/External SSD/Samples"),
            PathBuf::from("/Users/me/Samples"),
        ];
        save_places(&file, &places).unwrap();
        assert_eq!(load_places(&file).unwrap(), places);
        assert!(load_places(&dir.join("nope.txt")).unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
