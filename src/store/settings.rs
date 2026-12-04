//! User settings, kept in a small `key=value` text file.

use std::io;
use std::path::Path;

use crate::store;

/// The window's colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub const ALL: [Self; 2] = [Self::Dark, Self::Light];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Output device by name; `None` follows the system default.
    pub output_device: Option<String>,
    /// Listen to samples to tag them; off = names only.
    pub analyze: bool,
    /// Previews repeat until stopped.
    pub loop_playback: bool,
    /// Window stays above other apps.
    pub pin: bool,
    pub theme: Theme,
    /// No title bar or frame; dragged by the top bar.
    pub borderless: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            output_device: None,
            analyze: true,
            loop_playback: false,
            pin: false,
            theme: Theme::Dark,
            borderless: false,
        }
    }
}

/// Reads settings; a missing file gives the defaults, unknown lines are
/// skipped so older versions can read newer files.
pub fn load(path: &Path) -> io::Result<Settings> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(e) => return Err(e),
    };
    let mut s = Settings::default();
    for line in text.lines() {
        match line.split_once('=') {
            Some(("output_device", v)) if !v.is_empty() => s.output_device = Some(v.to_owned()),
            Some(("analyze", v)) => s.analyze = v.trim() != "false",
            Some(("loop", v)) => s.loop_playback = v.trim() == "true",
            Some(("pin", v)) => s.pin = v.trim() == "true",
            Some(("borderless", v)) => s.borderless = v.trim() == "true",
            Some(("theme", v)) => {
                s.theme = Theme::ALL
                    .into_iter()
                    .find(|t| t.key() == v.trim())
                    .unwrap_or_default();
            }
            _ => {}
        }
    }
    Ok(s)
}

pub fn save(path: &Path, s: &Settings) -> io::Result<()> {
    let mut text = String::new();
    if let Some(d) = &s.output_device {
        // Device names never contain newlines; strip them just in case.
        text.push_str(&format!("output_device={}\n", d.replace(['\n', '\r'], " ")));
    }
    text.push_str(&format!("analyze={}\n", s.analyze));
    text.push_str(&format!("loop={}\n", s.loop_playback));
    text.push_str(&format!("pin={}\n", s.pin));
    text.push_str(&format!("theme={}\n", s.theme.key()));
    text.push_str(&format!("borderless={}\n", s.borderless));
    store::write_atomic(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_file(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("cratedig-settings-{tag}-{}.txt", std::process::id()))
    }

    #[test]
    fn settings_round_trip() {
        let path = temp_file("rt");
        let s = Settings {
            output_device: Some("MacBook Pro Speakers".into()),
            analyze: false,
            loop_playback: true,
            pin: true,
            theme: Theme::Light,
            borderless: true,
        };
        save(&path, &s).unwrap();
        assert_eq!(load(&path).unwrap(), s);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_missing_file_is_default() {
        let s = load(&temp_file("missing")).unwrap();
        assert_eq!(s, Settings::default());
        assert!(s.analyze);
        assert!(!s.loop_playback);
        assert!(!s.pin);
        assert_eq!(s.theme, Theme::Dark);
        assert!(!s.borderless);
        assert_eq!(s.output_device, None);
    }

    #[test]
    fn settings_unknown_theme_is_dark() {
        let path = temp_file("theme");
        std::fs::write(&path, "theme=purple\n").unwrap();
        assert_eq!(load(&path).unwrap().theme, Theme::Dark);
        std::fs::write(&path, "theme=light\n").unwrap();
        assert_eq!(load(&path).unwrap().theme, Theme::Light);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_borderless_garbage_is_off() {
        let path = temp_file("borderless");
        std::fs::write(&path, "borderless=1\n").unwrap();
        assert!(!load(&path).unwrap().borderless);
        std::fs::write(&path, "borderless=true\n").unwrap();
        assert!(load(&path).unwrap().borderless);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_pin_garbage_is_off() {
        let path = temp_file("pin");
        std::fs::write(&path, "pin=yes\n").unwrap();
        assert!(!load(&path).unwrap().pin);
        std::fs::write(&path, "pin=true\n").unwrap();
        assert!(load(&path).unwrap().pin);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn settings_ignores_unknown_lines() {
        let path = temp_file("unknown");
        std::fs::write(&path, "theme=dark\nnonsense\nanalyze=false\n").unwrap();
        assert!(!load(&path).unwrap().analyze);
        std::fs::remove_file(path).unwrap();
    }
}
