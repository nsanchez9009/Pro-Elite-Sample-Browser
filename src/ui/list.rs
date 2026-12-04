//! Tag chips, column header and the sample rows.

use super::*;
use crate::library::naming::{Key as MusicKey, Mode};

impl App {
    pub(super) fn file_list(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if !self.loaded {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("Loading your library…").color(theme::pal().dim))
            });
            return;
        }
        if self.places.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new("Drag a sample folder onto this window to add it.")
                        .color(theme::pal().dim),
                );
            });
            return;
        }
        if self.library.is_empty() && !self.scanning {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("No audio files found in your places.").color(theme::pal().dim));
            });
            return;
        }

        self.tag_bar(ui, actions);
        self.list_header(ui, actions);

        let gap = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if self.scroll_to_top {
            self.scroll_to_top = false;
            self.scroll_to_selected = false;
            scroll = scroll.vertical_scroll_offset(0.0);
        } else if self.scroll_to_selected {
            self.scroll_to_selected = false;
            if let Some(pos) = self
                .selected
                .and_then(|id| self.visible.iter().position(|&v| v == id))
            {
                let (offset, view_h) = self.list_view;
                let top = pos as f32 * ROW_H;
                if top < offset {
                    scroll = scroll.vertical_scroll_offset(top);
                } else if top + ROW_H > offset + view_h {
                    scroll = scroll.vertical_scroll_offset(top + ROW_H - view_h);
                }
            }
        }

        let output = scroll.show_rows(ui, ROW_H, self.visible.len(), |ui, rows| {
            for &id in &self.visible[rows] {
                self.file_row(ui, id, actions);
            }
        });
        self.list_view = (output.state.clamped_offset().y, output.inner_rect.height());
        ui.spacing_mut().item_spacing.y = gap;
    }

    /// Clickable tag chips: click one to see only that, Cmd-click (Ctrl on
    /// other systems) to pick several, click again to undo.
    pub(super) fn tag_bar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let shuffled = matches!(self.sort, SortKey::Shuffle(_));
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(6, 5))
            .show(ui, |ui| {
                // The dice sit at the right; the chips wrap in what's left.
                let chips_w = (ui.available_width() - DIE_SIZE - 8.0).max(0.0);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(Vec2::new(chips_w, 0.0), |ui| self.tag_chips(ui, actions));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        let resp = die_button(ui, shuffled);
                        if resp.clicked() {
                            actions.push(Action::Shuffle);
                        }
                    });
                });
            });
    }

    pub(super) fn tag_chips(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let filter = self.tag_filter;
        let counts = &self.tag_counts;
        let add = ui.input(|i| i.modifiers.command || i.modifiers.shift);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            let resp = heart_chip(ui, counts.favorites(), filter.favorites);
            if resp.clicked() {
                let mut next = filter;
                next.favorites = !filter.favorites;
                actions.push(Action::TagFilter(next));
            }
            ui.add_space(6.0);
            for kind in [Kind::OneShot, Kind::Loop] {
                let on = filter.kind == Some(kind);
                let text = kind.label().unwrap_or_default();
                if tag_chip(ui, text, counts.kind(kind), on, Sense::click()).clicked() {
                    let mut next = filter;
                    next.kind = if on { None } else { Some(kind) };
                    actions.push(Action::TagFilter(next));
                }
            }
            self.key_chip(ui, actions);
            ui.add_space(6.0);
            for c in Category::ALL {
                let (on, n) = (filter.has(c), counts.category(c));
                // Hide tags this listing doesn't have, unless chosen,
                // so a chosen chip can always be clicked off.
                if n == 0 && !on {
                    continue;
                }
                let resp = tag_chip(ui, c.label(), n, on, Sense::click());
                if resp.clicked() {
                    let mut next = filter;
                    if add {
                        next.toggle(c);
                    } else {
                        next.only(c);
                    }
                    actions.push(Action::TagFilter(next));
                }
            }
            if !filter.is_empty() && tag_chip(ui, "Clear", 0, false, Sense::click()).clicked() {
                actions.push(Action::TagFilter(TagFilter::default()));
            }
        });
    }

    /// "Key", or the picked key; opens a picker of all 24 keys.
    fn key_chip(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let filter = self.tag_filter;
        let n = self.tag_counts.key();
        // Hidden when nothing here has a key, unless one is picked, so a
        // picked key can always be changed or cleared.
        if n == 0 && filter.key.is_none() {
            return;
        }
        let text = filter.key.map_or_else(|| "Key".to_owned(), |k| k.to_string());
        let resp = tag_chip(ui, &text, n, filter.key.is_some(), Sense::click());
        egui::Popup::menu(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let mut pick = |key: Option<MusicKey>| {
                    let mut next = filter;
                    next.key = key;
                    actions.push(Action::TagFilter(next));
                };
                ui.spacing_mut().item_spacing = Vec2::new(3.0, 4.0);
                let mut picked = false;
                if tag_chip(ui, "Any key", 0, filter.key.is_none(), Sense::click()).clicked() {
                    pick(None);
                    picked = true;
                }
                // Narrow windows get two rows of six notes per mode.
                let per_row = if ui.ctx().content_rect().width() < 400.0 {
                    6
                } else {
                    12
                };
                for mode in [Mode::Minor, Mode::Major] {
                    for first in (0..12).step_by(per_row) {
                        ui.horizontal(|ui| {
                            let label = match (first, mode) {
                                (0, Mode::Minor) => "minor",
                                (0, _) => "major",
                                _ => "",
                            };
                            ui.add_sized(
                                Vec2::new(36.0, 16.0),
                                egui::Label::new(
                                    egui::RichText::new(label).size(11.0).color(theme::pal().dim),
                                ),
                            );
                            for pitch in first..first + per_row as u8 {
                                let key = MusicKey { pitch, mode };
                                let name = MusicKey {
                                    pitch,
                                    mode: Mode::Unspecified,
                                }
                                .to_string();
                                if tag_chip(ui, &name, 0, filter.key == Some(key), Sense::click()).clicked() {
                                    pick(Some(key));
                                    picked = true;
                                }
                            }
                        });
                    }
                }
                if picked {
                    ui.close();
                }
            });
    }

    pub(super) fn list_header(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H + 2.0), Sense::hover());
        let size_w = self.size_col_w();
        let name_rect = Rect::from_min_max(rect.min, Pos2::new(rect.max.x - size_w, rect.max.y));
        let size_rect = Rect::from_min_max(Pos2::new(rect.max.x - size_w, rect.min.y), rect.max);
        let columns = [
            (name_rect, SortKey::Name, "Name", Align2::LEFT_CENTER),
            (size_rect, SortKey::Size, "Size", Align2::RIGHT_CENTER),
        ];
        let shown = if self.slim { 1 } else { 2 };
        for (r, key, text, align) in columns.into_iter().take(shown) {
            let resp = ui.interact(r, Id::unique(("sort", text)), Sense::click());
            let color = if resp.hovered() {
                theme::pal().text
            } else {
                theme::pal().dim
            };
            let left = align == Align2::LEFT_CENTER;
            let pos = if left {
                r.left_center() + Vec2::X * 6.0
            } else {
                r.right_center() - Vec2::X * 8.0
            };
            let text_rect = ui
                .painter()
                .text(pos, align, text, FontId::proportional(11.5), color);
            if self.sort == key {
                // The default fonts have no arrow glyphs, so draw the arrow.
                let x = if left {
                    text_rect.right() + 8.0
                } else {
                    text_rect.left() - 8.0
                };
                sort_arrow(ui.painter(), Pos2::new(x, r.center().y), self.ascending, color);
            }
            if resp.clicked() {
                actions.push(Action::Sort(key));
            }
        }
        ui.painter().hline(
            rect.x_range(),
            rect.bottom(),
            Stroke::new(1.0, theme::pal().hover),
        );
    }

    /// The Size column is left out of the slim layout.
    fn size_col_w(&self) -> f32 {
        if self.slim { 0.0 } else { SIZE_COL_W }
    }

    pub(super) fn file_row(&self, ui: &mut Ui, id: SampleId, actions: &mut Vec<Action>) {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click_and_drag());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let selected = self.selected == Some(id);
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, CornerRadius::ZERO, theme::pal().selected);
        } else if resp.hovered() {
            painter.rect_filled(rect, CornerRadius::ZERO, theme::pal().hover);
        }
        let text_color = if selected {
            theme::pal().selected_text
        } else {
            theme::pal().text
        };
        let font = FontId::proportional(12.0);

        let mut x = rect.left() + 4.0;
        let heart_rect = Rect::from_center_size(Pos2::new(x + 6.0, rect.center().y), Vec2::new(14.0, ROW_H));
        let heart = ui.interact(heart_rect, ui.scope_id().with(("heart", id)), Sense::click());
        let hearted = self.library.is_favorite(id);
        let heart_color = match (hearted, heart.hovered(), selected) {
            (true, _, true) => Some(theme::pal().selected_text),
            (true, _, false) => Some(theme::pal().heart),
            (false, true, _) => Some(theme::pal().text),
            (false, false, _) if resp.hovered() || selected => Some(theme::pal().dim),
            _ => None,
        };
        if let Some(color) = heart_color {
            draw_heart(ui.painter(), heart_rect.center(), 4.5, color, hearted);
        }
        x += 16.0;
        let painter = ui.painter();

        let name_clip = Rect::from_min_max(
            Pos2::new(x, rect.top()),
            Pos2::new(rect.right() - self.size_col_w() - 4.0, rect.bottom()),
        );
        painter.with_clip_rect(name_clip).text(
            Pos2::new(x, rect.center().y),
            Align2::LEFT_CENTER,
            self.library.file_name(id),
            font.clone(),
            text_color,
        );
        if !self.slim {
            painter.text(
                Pos2::new(rect.right() - 8.0, rect.center().y),
                Align2::RIGHT_CENTER,
                fmt_size(self.library.size(id)),
                font,
                if selected {
                    theme::pal().selected_text
                } else {
                    theme::pal().dim
                },
            );
        }

        if heart.clicked() {
            actions.push(Action::ToggleFavorite(id));
        } else if resp.drag_started() {
            actions.push(Action::Drag(id));
        } else if resp.clicked() {
            actions.push(Action::Select { id, play: true });
        }
        resp.context_menu(|ui| {
            let text = if self.library.is_favorite(id) {
                "Remove from Favorites"
            } else {
                "Add to Favorites"
            };
            if ui.button(text).clicked() {
                actions.push(Action::ToggleFavorite(id));
            }
            if ui.button(REVEAL_LABEL).clicked() {
                actions.push(Action::Reveal(id));
            }
            if ui.button("Copy Path").clicked() {
                ui.ctx()
                    .copy_text(self.library.abs_path(id).display().to_string());
            }
        });
    }
}
