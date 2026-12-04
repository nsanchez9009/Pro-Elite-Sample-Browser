//! Colors and text style.

use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, Color32, Vec2};

pub use crate::store::settings::Theme;

use super::ROW_H;

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub struct Palette {
    pub list_bg: Color32,
    pub panel_bg: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub offline: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub selected_text: Color32,
    pub heart: Color32,
    pub section: Color32,
    pub wave: Color32,
    pub wave_bg: Color32,
    pub playhead: Color32,
    pub tag_bg: Color32,
    pub tag_hover: Color32,
}

const DARK: Palette = Palette {
    list_bg: rgb(0x1E, 0x1E, 0x1E),
    panel_bg: rgb(0x28, 0x28, 0x28),
    text: rgb(0xC8, 0xC8, 0xC8),
    dim: rgb(0x8C, 0x8C, 0x8C),
    offline: rgb(0x66, 0x66, 0x66),
    hover: rgb(0x2C, 0x2C, 0x2C),
    selected: rgb(0x8F, 0xA2, 0xB5),
    selected_text: rgb(0x12, 0x12, 0x12),
    heart: rgb(0xE8, 0x4A, 0x5F),
    section: rgb(0x78, 0x78, 0x78),
    wave: rgb(0x9A, 0xA8, 0xB6),
    wave_bg: rgb(0x19, 0x19, 0x19),
    playhead: rgb(0xF2, 0x8C, 0x28),
    tag_bg: rgb(0x3A, 0x3A, 0x3A),
    tag_hover: rgb(0x46, 0x46, 0x46),
};

/// Mid grays with dark text, like Ableton's light theme: easy on the eyes
/// next to a DAW, never white.
const LIGHT: Palette = Palette {
    list_bg: rgb(0xC6, 0xC6, 0xC6),
    panel_bg: rgb(0xB4, 0xB4, 0xB4),
    text: rgb(0x16, 0x16, 0x16),
    dim: rgb(0x4C, 0x4C, 0x4C),
    offline: rgb(0x80, 0x80, 0x80),
    hover: rgb(0xBA, 0xBA, 0xBA),
    selected: rgb(0x8C, 0xB4, 0xCC),
    selected_text: rgb(0x10, 0x10, 0x10),
    heart: rgb(0xC0, 0x22, 0x3A),
    section: rgb(0x5A, 0x5A, 0x5A),
    wave: rgb(0x2E, 0x45, 0x5A),
    wave_bg: rgb(0xD4, 0xD4, 0xD4),
    playhead: rgb(0xC8, 0x5A, 0x00),
    tag_bg: rgb(0xA4, 0xA4, 0xA4),
    tag_hover: rgb(0x98, 0x98, 0x98),
};

pub const fn palette(theme: Theme) -> &'static Palette {
    match theme {
        Theme::Dark => &DARK,
        Theme::Light => &LIGHT,
    }
}

/// The theme being drawn. Only the UI thread sets it, in `apply_style`.
static LIGHT_ON: AtomicBool = AtomicBool::new(false);

/// The current colors.
pub fn pal() -> &'static Palette {
    palette(if LIGHT_ON.load(Ordering::Relaxed) {
        Theme::Light
    } else {
        Theme::Dark
    })
}

pub(super) fn apply_style(ctx: &egui::Context, theme: Theme) {
    LIGHT_ON.store(theme == Theme::Light, Ordering::Relaxed);
    let p = palette(theme);
    let (preference, base) = match theme {
        Theme::Dark => (egui::ThemePreference::Dark, egui::Visuals::dark()),
        Theme::Light => (egui::ThemePreference::Light, egui::Visuals::light()),
    };
    ctx.set_theme(preference);
    ctx.all_styles_mut(|style| {
        style.visuals = base.clone();
        style.visuals.panel_fill = p.panel_bg;
        style.visuals.window_fill = p.panel_bg;
        style.visuals.extreme_bg_color = p.list_bg;
        style.visuals.override_text_color = Some(p.text);
        // Buttons, checkboxes and drop-downs in the theme's grays.
        for w in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
            &mut style.visuals.widgets.open,
        ] {
            w.bg_fill = p.tag_bg;
            w.weak_bg_fill = p.tag_bg;
        }
        style.visuals.widgets.hovered.weak_bg_fill = p.tag_hover;
        style.visuals.widgets.hovered.bg_fill = p.tag_hover;
        style.visuals.selection.bg_fill = p.selected;
        style.spacing.item_spacing = Vec2::new(6.0, 4.0);
        style.spacing.interact_size.y = ROW_H;
        for (text_style, font) in &mut style.text_styles {
            font.size = match text_style {
                egui::TextStyle::Small => 10.5,
                egui::TextStyle::Heading => 15.0,
                _ => 12.0,
            };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance, 0 (black) to 1 (white).
    fn luminance(c: Color32) -> f32 {
        let lin = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn text_is_readable_in_both_themes() {
        for theme in Theme::ALL {
            let p = palette(theme);
            assert!(contrast(p.text, p.list_bg) >= 7.0, "{theme:?} text");
            assert!(contrast(p.text, p.panel_bg) >= 7.0, "{theme:?} panel text");
            assert!(
                contrast(p.selected_text, p.selected) >= 7.0,
                "{theme:?} selection"
            );
            assert!(contrast(p.dim, p.list_bg) >= 3.0, "{theme:?} dim");
            assert!(contrast(p.wave, p.wave_bg) >= 3.0, "{theme:?} waveform");
        }
    }

    #[test]
    fn light_theme_is_a_mid_gray() {
        let p = palette(Theme::Light);
        for bg in [p.list_bg, p.panel_bg] {
            let l = luminance(bg);
            assert!((0.3..=0.6).contains(&l), "luminance {l}");
        }
    }

    #[test]
    fn dark_theme_is_unchanged() {
        let p = palette(Theme::Dark);
        assert_eq!(p.list_bg, Color32::from_rgb(0x1E, 0x1E, 0x1E));
        assert_eq!(p.panel_bg, Color32::from_rgb(0x28, 0x28, 0x28));
        assert_eq!(p.text, Color32::from_rgb(0xC8, 0xC8, 0xC8));
    }
}
