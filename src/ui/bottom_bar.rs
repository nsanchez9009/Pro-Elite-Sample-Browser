//! Tags of the selected sample, transport, and the waveform.

use super::*;

impl App {
    pub(super) fn bottom_bar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        self.drag_area(ui);
        ui.add_space(4.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            let playing = self.preview.is_playing();
            let hint = if playing { "Stop (Space)" } else { "Play (Space)" };
            if transport_button(ui, playing, self.selected.is_some())
                .on_hover_text(hint)
                .clicked()
            {
                actions.push(Action::TogglePlay);
            }
            if loop_button(ui, self.settings.loop_playback)
                .on_hover_text("Loop the preview")
                .clicked()
            {
                actions.push(Action::ToggleLoop);
            }
            ui.add_space(4.0);
            // Chips wrap onto more lines in a narrow window; a message gets
            // part of the row.
            let status_w = if self.status.is_some() {
                ui.available_width() * 0.45
            } else {
                0.0
            };
            let chips_w = (ui.available_width() - status_w).max(0.0);
            ui.allocate_ui(Vec2::new(chips_w, 0.0), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if let Some(id) = self.selected {
                        for tag in tag_texts(&self.library, id) {
                            tag_chip(ui, &tag, 0, false, Sense::hover());
                        }
                    }
                });
            });
            // Messages live down here so they never shift the list around.
            if let Some(msg) = &self.status {
                let mut dismiss = false;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    dismiss = ui.small_button("×").on_hover_text("Dismiss").clicked();
                    let text = egui::RichText::new(msg).color(theme::pal().playhead).small();
                    ui.add(egui::Label::new(text).truncate()).on_hover_text(msg);
                });
                if dismiss {
                    self.status = None;
                }
            }
        });
        ui.add_space(3.0);
        self.waveform(ui, actions);
        ui.add_space(4.0);
    }

    pub(super) fn waveform(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let wave_h = if self.slim { 26.0 } else { 34.0 };
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), wave_h), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(2), theme::pal().wave_bg);

        let Some((clip_id, clip)) = &self.clip else {
            return;
        };
        if self.selected != Some(*clip_id) || clip.peaks.is_empty() {
            return;
        }
        let mid = rect.center().y;
        let half = rect.height() * 0.45;
        let cols = rect.width().max(1.0) as usize;
        let n = clip.peaks.len();
        for col in 0..cols {
            let peak = clip.peaks[(col * n / cols).min(n - 1)];
            // Whole pixels, at least 1px tall, so silence reads as a solid line.
            let x = (rect.left() + col as f32).floor();
            let top = (mid - peak * half).floor();
            let bottom = (mid + peak * half).ceil().max(top + 1.0);
            let bar = Rect::from_min_max(Pos2::new(x, top), Pos2::new(x + 1.0, bottom));
            painter.rect_filled(bar, CornerRadius::ZERO, theme::pal().wave);
        }
        // Click or drag anywhere to play from there.
        let at = |x: f32| ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        if let Some(p) = resp.hover_pos()
            && !resp.dragged()
        {
            let x = p.x.round() + 0.5;
            painter.line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                Stroke::new(1.0, theme::pal().dim),
            );
        }
        // Holding still mid-drag needn't restart playback every frame.
        let moved = resp.dragged() && resp.drag_delta().x != 0.0;
        if (resp.clicked() || resp.drag_started() || moved)
            && let Some(p) = resp.interact_pointer_pos()
        {
            actions.push(Action::PlayAt(at(p.x)));
        }
        if let Some(pos) = self.preview.position() {
            let t = (pos.as_secs_f32() / clip.duration.as_secs_f32().max(f32::EPSILON)).clamp(0.0, 1.0);
            let x = rect.left() + t * rect.width();
            painter.line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                Stroke::new(1.5, theme::pal().playhead),
            );
        }
    }
}

pub(super) fn tag_texts(lib: &Library, id: SampleId) -> Vec<String> {
    let t = lib.tags(id);
    let mut out = Vec::new();
    if let Some(k) = t.kind.label() {
        out.push(k.to_owned());
    }
    // The primary category first, then the rest.
    out.extend(t.primary.map(|c| c.label().to_owned()));
    out.extend(
        t.categories
            .iter()
            .filter(|&c| Some(c) != t.primary)
            .map(|c| c.label().to_owned()),
    );
    if let Some(bpm) = t.bpm {
        out.push(format!("{bpm} BPM"));
    }
    if let Some(key) = t.key {
        out.push(key.to_string());
    }
    out
}
