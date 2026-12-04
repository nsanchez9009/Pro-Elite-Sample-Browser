//! Samples the user hearted. Stored by absolute path, one per line, so they
//! survive rescans and stay readable by hand.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use crate::store;

#[derive(Debug, Default)]
pub struct Favorites {
    paths: HashSet<PathBuf>,
}

impl Favorites {
    /// Loads favorites. Without a favorites file yet, samples that had a
    /// color label (older versions, `labels_file`) start out as favorites.
    pub fn load(file: &Path, labels_file: &Path) -> io::Result<Self> {
        let (text, labels) = match std::fs::read_to_string(file) {
            Ok(t) => (t, false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => match std::fs::read_to_string(labels_file) {
                Ok(t) => (t, true),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
                Err(e) => return Err(e),
            },
            Err(e) => return Err(e),
        };
        let paths = text
            .lines()
            .filter_map(|line| {
                if labels {
                    line.split_once('\t').map(|(_, p)| p)
                } else {
                    Some(line)
                }
            })
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .collect();
        Ok(Self { paths })
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        let mut lines: Vec<String> = self
            .paths
            .iter()
            .filter_map(|p| Some(format!("{}\n", p.to_str()?)))
            .collect();
        lines.sort_unstable();
        store::write_atomic(file, lines.concat().as_bytes())
    }

    #[cfg(test)]
    pub fn contains(&self, path: &Path) -> bool {
        self.paths.contains(path)
    }

    pub fn set(&mut self, path: PathBuf, on: bool) {
        if on {
            self.paths.insert(path);
        } else {
            self.paths.remove(&path);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Path> {
        self.paths.iter().map(PathBuf::as_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cratedig-fav-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn save_and_load() {
        let d = dir("rt");
        let file = d.join("favorites.txt");
        let mut fav = Favorites::default();
        fav.set("/a/kick.wav".into(), true);
        fav.set("/a/snare.wav".into(), true);
        fav.set("/a/snare.wav".into(), false);
        fav.save(&file).unwrap();
        let loaded = Favorites::load(&file, &d.join("labels.tsv")).unwrap();
        assert!(loaded.contains(Path::new("/a/kick.wav")));
        assert!(!loaded.contains(Path::new("/a/snare.wav")));
        assert_eq!(loaded.iter().count(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn old_color_labels_become_favorites() {
        let d = dir("import");
        let labels = d.join("labels.tsv");
        std::fs::write(&labels, "Orange\t/a/kick.wav\nBlue\t/a/pad.wav\nnonsense\n").unwrap();
        let fav = Favorites::load(&d.join("favorites.txt"), &labels).unwrap();
        assert!(fav.contains(Path::new("/a/kick.wav")) && fav.contains(Path::new("/a/pad.wav")));
        assert_eq!(fav.iter().count(), 2);
        // Once favorites exist, the old file is no longer read.
        let file = d.join("favorites.txt");
        Favorites::default().save(&file).unwrap();
        assert_eq!(Favorites::load(&file, &labels).unwrap().iter().count(), 0);
        assert_eq!(
            Favorites::load(&d.join("none.txt"), &d.join("none.tsv"))
                .unwrap()
                .iter()
                .count(),
            0
        );
        std::fs::remove_dir_all(d).unwrap();
    }
}
