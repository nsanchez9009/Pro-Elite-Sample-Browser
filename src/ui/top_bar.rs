//! Search, analysis progress, the pin and gear, and the Settings window. In
//! the slim layout also the scope drop-down, and progress as a percentage.

use super::*;

impl App {
    pub(super) fn top_bar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        self.drag_area(ui);
        ui.horizontal(|ui| {
            self.window_grip(ui);
            if self.slim {
                self.scope_menu(ui, actions);
            }
            let count = if self.loaded {
                let n = self.visible.len();
                format!("{} {}", fmt_count(n), if n == 1 { "sample" } else { "samples" })
            } else {
                "Loading…".to_owned()
            };
            let right_w = match (self.slim, self.analysis.is_some()) {
                (true, true) => 120.0,
                (true, false) => 70.0,
                (false, true) => 360.0,
                (false, false) => 140.0,
            } + if self.settings.borderless { 24.0 } else { 0.0 };
            let edit = TextEdit::singleline(&mut self.search)
                .id(search_id())
                .hint_text(SEARCH_HINT)
                .desired_width((ui.available_width() - right_w).max(60.0));
            let resp = ui.add(edit);
            if self.focus_search {
                self.focus_search = false;
                resp.request_focus();
                // Select what's there so typing replaces it, like most apps.
                if let Some(mut state) = TextEdit::load_state(ui.ctx(), resp.id) {
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::select_all_str(&self.search)));
                    state.store(ui.ctx(), resp.id);
                }
            }
            if resp.changed() {
                self.visible_dirty = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.settings.borderless {
                    if close_button(ui).on_hover_text("Close").clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    ui.add_space(2.0);
                }
                if gear_button(ui).on_hover_text("Settings").clicked() {
                    self.settings_open = !self.settings_open;
                    if self.settings_open {
                        self.devices = crate::audio::output_devices();
                    }
                }
                ui.add_space(4.0);
                let pin_tip = if self.settings.pin {
                    "Kept on top of other windows (click to stop)"
                } else {
                    "Keep on top of other windows"
                };
                if pin_button(ui, self.settings.pin).on_hover_text(pin_tip).clicked() {
                    actions.push(Action::TogglePin);
                }
                ui.add_space(4.0);
                if let Some((done, total)) = self.analysis
                    && self.slim
                {
                    self.compact_progress(ui, done, total);
                } else if let Some((done, total)) = self.analysis {
                    let label = if self.analysis_paused { "Resume" } else { "Pause" };
                    if ui.small_button(label).clicked() {
                        self.analysis_paused = !self.analysis_paused;
                        self.analyzer.set_paused(self.analysis_paused);
                    }
                    let text = format!("Analyzing {} / {}", fmt_count(done), fmt_count(total));
                    ui.label(egui::RichText::new(text).color(theme::pal().dim))
                        .on_hover_text(
                            "Listening to your samples to tag them. Runs once; later only new files.",
                        );
                    if !self.analysis_paused {
                        ui.add(egui::Spinner::new().size(10.0));
                    }
                    ui.add_space(8.0);
                }
                if !self.slim {
                    ui.label(egui::RichText::new(count).color(theme::pal().dim));
                }
                if self.scanning && self.loaded {
                    ui.add(egui::Spinner::new().size(10.0))
                        .on_hover_text("Checking your folders for changes");
                }
            });
        });
    }

    /// The sidebar's lists in a drop-down; picking a view closes it.
    fn scope_menu(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        // Leave the search box room at the narrowest sizes.
        let max_chars = if ui.available_width() < 360.0 { 10 } else { 16 };
        let label = shorten(&sidebar::scope_label(&self.library, self.scope), max_chars);
        let resp = scope_button(ui, &label).on_hover_text("Choose what to browse");
        let max_h = (ui.ctx().content_rect().height() * 0.7).max(120.0);
        egui::Popup::menu(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .width(220.0)
            .show(|ui| {
                let before = actions.len();
                egui::ScrollArea::vertical()
                    .max_height(max_h)
                    .show(ui, |ui| self.nav(ui, actions));
                if actions[before..].iter().any(|a| matches!(a, Action::Scope(_))) {
                    ui.close();
                }
            });
    }

    /// "42%"; click to pause or resume.
    fn compact_progress(&mut self, ui: &mut Ui, done: usize, total: usize) {
        let pct = done * 100 / total.max(1);
        let paused = self.analysis_paused;
        let color = if paused {
            theme::pal().offline
        } else {
            theme::pal().dim
        };
        let tip = format!(
            "{} {} / {}. Click to {}.",
            if paused { "Paused at" } else { "Analyzing" },
            fmt_count(done),
            fmt_count(total),
            if paused { "resume" } else { "pause" },
        );
        let label =
            egui::Label::new(egui::RichText::new(format!("{pct}%")).color(color)).sense(Sense::click());
        if ui.add(label).on_hover_text(tip).clicked() {
            self.analysis_paused = !paused;
            self.analyzer.set_paused(self.analysis_paused);
        }
        if !paused {
            ui.add(egui::Spinner::new().size(10.0));
        }
    }

    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_open;
        let mut changed = false;
        let mut analyze_changed = false;
        let mut analyze_again = false;
        let mut theme_changed = false;
        let mut borderless_changed = false;
        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::RIGHT_TOP, Vec2::new(-8.0, 36.0))
            .show(ctx, |ui| {
                egui::Grid::new("settings")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("Output");
                        let current = self.settings.output_device.clone();
                        egui::ComboBox::from_id_salt("output")
                            .width(if self.slim { 140.0 } else { 220.0 })
                            .selected_text(current.as_deref().unwrap_or("System default"))
                            .show_ui(ui, |ui| {
                                let choices =
                                    std::iter::once(None).chain(self.devices.iter().map(|d| Some(d.clone())));
                                for choice in choices {
                                    let text = choice.as_deref().unwrap_or("System default").to_owned();
                                    if ui.selectable_label(current == choice, text).clicked()
                                        && current != choice
                                    {
                                        self.settings.output_device = choice;
                                        changed = true;
                                    }
                                }
                            });
                        ui.end_row();

                        ui.label("Theme");
                        ui.horizontal(|ui| {
                            for theme in theme::Theme::ALL {
                                if ui
                                    .selectable_label(self.settings.theme == theme, theme.label())
                                    .clicked()
                                    && self.settings.theme != theme
                                {
                                    self.settings.theme = theme;
                                    theme_changed = true;
                                }
                            }
                        });
                        ui.end_row();

                        ui.label("Window");
                        borderless_changed = ui
                            .checkbox(&mut self.settings.borderless, "Borderless")
                            .on_hover_text("No title bar. Drag the top bar to move the window.")
                            .changed();
                        ui.end_row();

                        ui.label("Analysis");
                        analyze_changed = ui
                            .checkbox(&mut self.settings.analyze, "Listen to samples to tag them")
                            .changed();
                        ui.end_row();

                        ui.label("");
                        analyze_again = ui
                            .add_enabled(self.settings.analyze, egui::Button::new("Analyze again"))
                            .on_hover_text("Forget what was learned and listen to everything again")
                            .clicked();
                        ui.end_row();
                    });
            });
        self.settings_open = open;
        if analyze_changed {
            if self.settings.analyze {
                self.start_analysis();
            } else {
                self.stop_analysis();
            }
        }
        if analyze_again {
            if let Err(e) = self.analyzer.clear_cache() {
                self.status = Some(format!("Couldn't delete the old analysis: {e}"));
            }
            self.start_analysis();
        }
        if changed {
            self.preview.set_device(self.settings.output_device.clone());
        }
        if theme_changed {
            apply_style(ctx, self.settings.theme);
        }
        if borderless_changed {
            frame::apply_borderless(ctx, self.settings.borderless);
        }
        if changed || analyze_changed || theme_changed || borderless_changed {
            self.save_settings();
        }
    }
}

/// At most `max` characters, with "…" when cut.
pub(super) fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
