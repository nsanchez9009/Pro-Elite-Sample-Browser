//! Color labels the user puts on samples (the sidebar's color list).
//!
//! Stored by absolute path in a small text file, one `color<TAB>path` per
//! line, so labels survive rescans and stay readable by hand.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::store;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Label {
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Gray,
}

impl Label {
    pub const ALL: [Self; 6] = [
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
        Self::Gray,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Gray => "Gray",
        }
    }

    /// sRGB color of the label's dot.
    pub const fn rgb(self) -> [u8; 3] {
        match self {
            Self::Orange => [0xF2, 0x8C, 0x28],
            Self::Yellow => [0xE8, 0xC8, 0x3A],
            Self::Green => [0x5C, 0xC0, 0x5A],
            Self::Blue => [0x4A, 0x90, 0xE2],
            Self::Purple => [0x9B, 0x6B, 0xDB],
            Self::Gray => [0x8E, 0x8E, 0x8E],
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.name().eq_ignore_ascii_case(s))
    }
}

#[derive(Debug, Default)]
pub struct Labels {
    by_path: HashMap<PathBuf, Label>,
}

impl Labels {
    /// Loads labels; a missing file means no labels yet.
    pub fn load(file: &Path) -> io::Result<Self> {
        let text = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let by_path = text
            .lines()
            .filter_map(|line| {
                let (label, path) = line.split_once('\t')?;
                Some((PathBuf::from(path), Label::parse(label)?))
            })
            .collect();
        Ok(Self { by_path })
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        let mut lines: Vec<String> = self
            .by_path
            .iter()
            .filter_map(|(path, label)| Some(format!("{}\t{}\n", label.name(), path.to_str()?)))
            .collect();
        lines.sort_unstable();
        store::write_atomic(file, lines.concat().as_bytes())
    }

    #[cfg(test)]
    pub fn get(&self, path: &Path) -> Option<Label> {
        self.by_path.get(path).copied()
    }

    pub fn set(&mut self, path: PathBuf, label: Option<Label>) {
        match label {
            Some(l) => self.by_path.insert(path, l),
            None => self.by_path.remove(&path),
        };
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Path, Label)> {
        self.by_path.iter().map(|(p, l)| (p.as_path(), *l))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("cratedig-labels-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("labels.tsv");

        let mut labels = Labels::default();
        labels.set("/a/kick.wav".into(), Some(Label::Orange));
        labels.set("/a/snare.wav".into(), Some(Label::Blue));
        labels.set("/a/snare.wav".into(), None);
        labels.save(&file).unwrap();

        let loaded = Labels::load(&file).unwrap();
        assert_eq!(loaded.get(Path::new("/a/kick.wav")), Some(Label::Orange));
        assert_eq!(loaded.get(Path::new("/a/snare.wav")), None);
        assert!(Labels::load(&dir.join("missing.tsv")).unwrap().by_path.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
