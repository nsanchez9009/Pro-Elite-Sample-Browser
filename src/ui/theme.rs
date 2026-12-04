//! Colors and text style.

use eframe::egui::{self, Color32, Vec2};

use super::ROW_H;

pub const LIST_BG: Color32 = Color32::from_rgb(0x1E, 0x1E, 0x1E);
pub const PANEL_BG: Color32 = Color32::from_rgb(0x28, 0x28, 0x28);
pub const TEXT: Color32 = Color32::from_rgb(0xC8, 0xC8, 0xC8);
pub const DIM: Color32 = Color32::from_rgb(0x8C, 0x8C, 0x8C);
pub const OFFLINE: Color32 = Color32::from_rgb(0x66, 0x66, 0x66);
pub const HOVER: Color32 = Color32::from_rgb(0x2C, 0x2C, 0x2C);
pub const SELECTED: Color32 = Color32::from_rgb(0x8F, 0xA2, 0xB5);
pub const SELECTED_TEXT: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
pub const HEART: Color32 = Color32::from_rgb(0xE8, 0x4A, 0x5F);
pub const SECTION: Color32 = Color32::from_rgb(0x78, 0x78, 0x78);
pub const WAVE: Color32 = Color32::from_rgb(0x9A, 0xA8, 0xB6);
pub const WAVE_BG: Color32 = Color32::from_rgb(0x19, 0x19, 0x19);
pub const PLAYHEAD: Color32 = Color32::from_rgb(0xF2, 0x8C, 0x28);
pub const TAG_BG: Color32 = Color32::from_rgb(0x3A, 0x3A, 0x3A);
pub const TAG_HOVER: Color32 = Color32::from_rgb(0x46, 0x46, 0x46);

pub(super) fn apply_style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(|style| {
        style.visuals.panel_fill = PANEL_BG;
        style.visuals.window_fill = PANEL_BG;
        style.visuals.extreme_bg_color = LIST_BG;
        style.visuals.override_text_color = Some(TEXT);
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
