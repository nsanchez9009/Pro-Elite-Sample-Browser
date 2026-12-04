//! The window: sidebar, file list, tags and waveform, in the spirit of
//! Ableton's browser.
//!
//! Drawing never touches the disk. Indexing and decoding run on background
//! threads that wake the UI when they have something; with nothing playing
//! and no input, the app does no work at all.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Id, Key, Modifiers, Pos2, Rect, Sense, Stroke, TextEdit, Ui,
    Vec2, collapsing_header::CollapsingState,
};

use crate::analysis::{AnalysisEvent, Analyzer, WorkItem};
use crate::audio::{Clip, Loader, Preview};
use crate::drag_out;
use crate::favorites::Favorites;
use crate::library::{FolderId, Library, SampleId, Scope, SortKey, TagCounts, TagFilter, display_name};
use crate::naming::{Category, Group, Kind, tags_for};
use crate::scan::{IndexEvent, Indexer};
use crate::settings::{self, Settings};
use crate::store;

const ROW_H: f32 = 18.0;
const SIZE_COL_W: f32 = 72.0;
const PLAYHEAD_FPS: f32 = 30.0;
/// Visible rows sent to the front of the analysis queue when the view changes.
const PRIORITIZE_VISIBLE: usize = 500;

mod theme {
    use eframe::egui::Color32;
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
}

/// Something the user did while a frame was being drawn. Collected during
/// drawing (which borrows the library) and applied afterwards.
enum Action {
    Scope(Scope),
    TagFilter(TagFilter),
    Select {
        id: SampleId,
        play: bool,
    },
    Drag(SampleId),
    ToggleFavorite(SampleId),
    Reveal(SampleId),
    Sort(SortKey),
    /// A new random order.
    Shuffle,
    /// Play or stop the selected sample.
    TogglePlay,
    ToggleLoop,
    /// Play the selected sample from this fraction of its length.
    PlayAt(f32),
    RemovePlace(usize),
}

struct Files {
    places: PathBuf,
    index: PathBuf,
    favorites: PathBuf,
    /// Color labels from older versions, read once to seed favorites.
    old_labels: PathBuf,
    settings: PathBuf,
    analysis: PathBuf,
}

pub struct App {
    files: Option<Files>,
    places: Vec<PathBuf>,
    favorites: Favorites,
    indexer: Indexer,
    analyzer: Analyzer,
    /// (done, total) while analysis runs.
    analysis: Option<(usize, usize)>,
    analysis_paused: bool,
    /// The view whose first rows were last sent to the analysis queue.
    prioritized: Option<(Scope, String, TagFilter)>,
    library: Library,
    /// False until the first library (cached or scanned) arrives.
    loaded: bool,
    scanning: bool,

    scope: Scope,
    search: String,
    /// The chips above the list. Kept when the scope changes, so "only
    /// kicks" carries from folder to folder.
    tag_filter: TagFilter,
    /// What each chip would show for the current scope and search.
    tag_counts: TagCounts,
    sort: SortKey,
    ascending: bool,
    visible: Vec<SampleId>,
    visible_dirty: bool,

    selected: Option<SampleId>,
    scroll_to_selected: bool,
    /// Jump the list to its top on the next frame (after a shuffle).
    scroll_to_top: bool,
    /// List scroll offset and height from the last frame.
    list_view: (f32, f32),
    focus_search: bool,

    loader: Option<Loader>,
    preview: Preview,
    /// Decode in flight: request id, sample, play when ready.
    pending: Option<(u64, SampleId, bool)>,
    clip: Option<(SampleId, Arc<Clip>)>,

    status: Option<String>,

    settings: Settings,
    settings_open: bool,
    /// Output devices, listed when the Settings window opens.
    devices: Vec<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, extra_places: Vec<PathBuf>) -> Self {
        apply_style(&cc.egui_ctx);

        let mut status = None;
        let files = store::data_dir().map(|d| Files {
            places: d.join("places.txt"),
            index: d.join("index.bin"),
            favorites: d.join("favorites.txt"),
            old_labels: d.join("labels.tsv"),
            settings: d.join("settings.txt"),
            analysis: d.join("analysis.bin"),
        });
        if files.is_none() {
            status = Some("Can't find a folder for settings; nothing will be saved.".to_owned());
        }

        let mut places = files
            .as_ref()
            .map_or_else(|| Ok(Vec::new()), |f| store::load_places(&f.places))
            .unwrap_or_else(|e| {
                status = Some(format!("Couldn't read your places: {e}"));
                Vec::new()
            });
        let favorites = files
            .as_ref()
            .map_or_else(
                || Ok(Favorites::default()),
                |f| Favorites::load(&f.favorites, &f.old_labels),
            )
            .unwrap_or_else(|e| {
                status = Some(format!("Couldn't read your favorites: {e}"));
                Favorites::default()
            });

        let settings = files
            .as_ref()
            .map_or_else(|| Ok(Settings::default()), |f| settings::load(&f.settings))
            .unwrap_or_else(|e| {
                status = Some(format!("Couldn't read your settings: {e}"));
                Settings::default()
            });
        let mut preview = Preview::default();
        preview.set_looping(settings.loop_playback);
        if let Some(name) = &settings.output_device {
            if let Err(msg) = crate::audio::pick_device(&crate::audio::output_devices(), Some(name)) {
                status = Some(msg);
            }
            preview.set_device(Some(name.clone()));
        }

        let mut added = false;
        for p in extra_places {
            if !places.contains(&p) {
                places.push(p);
                added = true;
            }
        }

        let ctx = cc.egui_ctx.clone();
        let index_file = files.as_ref().map_or_else(
            || std::env::temp_dir().join("cratedig-index.bin"),
            |f| f.index.clone(),
        );
        let indexer = Indexer::new(index_file, move || ctx.request_repaint());

        let ctx = cc.egui_ctx.clone();
        let analysis_file = files.as_ref().map_or_else(
            || std::env::temp_dir().join("cratedig-analysis.bin"),
            |f| f.analysis.clone(),
        );
        let analyzer = Analyzer::new(analysis_file, move || ctx.request_repaint());

        let ctx = cc.egui_ctx.clone();
        let loader = Loader::new(move || ctx.request_repaint())
            .map_err(|e| status = Some(format!("Previews are off: {e}")))
            .ok();

        let mut app = Self {
            files,
            places,
            favorites,
            indexer,
            analyzer,
            analysis: None,
            analysis_paused: false,
            prioritized: None,
            library: Library::default(),
            loaded: false,
            scanning: false,
            scope: Scope::All,
            search: String::new(),
            tag_filter: TagFilter::default(),
            tag_counts: TagCounts::default(),
            sort: SortKey::Name,
            ascending: true,
            visible: Vec::new(),
            visible_dirty: true,
            selected: None,
            scroll_to_selected: false,
            scroll_to_top: false,
            list_view: (0.0, 0.0),
            focus_search: false,
            loader,
            preview,
            pending: None,
            clip: None,
            status,
            settings,
            settings_open: false,
            devices: Vec::new(),
        };
        if added {
            app.save_places();
        }
        app.reindex();
        app
    }

    // ---- state changes -------------------------------------------------------

    fn reindex(&mut self) {
        self.scanning = true;
        self.indexer.start(self.places.clone());
    }

    fn save_places(&mut self) {
        if let Some(f) = &self.files
            && let Err(e) = store::save_places(&f.places, &self.places)
        {
            self.status = Some(format!("Couldn't save your places: {e}"));
        }
    }

    fn add_place(&mut self, dir: PathBuf) {
        if !self.places.contains(&dir) {
            self.places.push(dir);
            self.save_places();
            self.reindex();
        }
    }

    fn remove_place(&mut self, index: usize) {
        if index < self.places.len() {
            self.places.remove(index);
            self.save_places();
            self.scope = Scope::All;
            self.reindex();
        }
    }

    /// Swaps in a freshly built library, keeping the selection and the open
    /// folder when they still exist.
    fn install_library(&mut self, mut library: Library) {
        for path in self.favorites.iter() {
            if let Some(id) = library.find(path) {
                library.set_favorite(id, true);
            }
        }
        let selected_path = self.selected.map(|id| self.library.abs_path(id));
        let folder = match self.scope {
            Scope::Folder(f) => Some(self.library.folder_trail(f)),
            _ => None,
        };

        self.library = library;
        self.loaded = true;
        self.selected = selected_path.and_then(|p| self.library.find(&p));
        if let Some((root, trail)) = folder {
            self.scope = self
                .library
                .folder_at(root, &trail)
                .map_or(Scope::All, Scope::Folder);
        }
        // Ids changed; a decoded clip or a pending decode may now point at
        // the wrong file.
        self.clip = None;
        self.pending = None;
        self.visible_dirty = true;
        self.start_analysis();
    }

    /// Listens to the whole library in the background (cached results come
    /// back at once), if the user wants that.
    fn start_analysis(&mut self) {
        if !self.settings.analyze {
            return;
        }
        let lib = &self.library;
        let items: Vec<WorkItem> = (0..lib.len() as SampleId)
            .map(|id| {
                let (root, rel_path, size, mtime) = lib.analysis_key(id);
                WorkItem {
                    id,
                    root,
                    rel_path: rel_path.to_owned(),
                    size,
                    mtime,
                }
            })
            .collect();
        self.analysis = Some((0, items.len()));
        self.prioritized = None;
        self.analyzer.start(lib.roots().to_vec(), items);
        self.analyzer.set_paused(self.analysis_paused);
    }

    /// Stops listening and goes back to tags from names alone.
    fn stop_analysis(&mut self) {
        self.analyzer.stop();
        self.analysis = None;
        let lib = &self.library;
        let names: Vec<_> = (0..lib.len() as SampleId)
            .map(|id| (id, tags_for(lib.rel_path(id))))
            .collect();
        self.library.set_tags(&names);
        self.visible_dirty = true;
    }

    fn toggle_favorite(&mut self, id: SampleId) {
        let on = !self.library.is_favorite(id);
        self.library.set_favorite(id, on);
        self.favorites.set(self.library.abs_path(id), on);
        if let Some(f) = &self.files
            && let Err(e) = self.favorites.save(&f.favorites)
        {
            self.status = Some(format!("Couldn't save your favorites: {e}"));
        }
        // Counts change; with the heart filter on, the row may go.
        self.visible_dirty = true;
    }

    fn select(&mut self, id: SampleId, play: bool) {
        let changed = self.selected != Some(id);
        if changed && self.analysis.is_some() {
            self.analyzer.prioritize(&[id]);
        }
        self.selected = Some(id);
        if changed {
            self.preview.stop();
        }
        match &self.clip {
            Some((clip_id, clip)) if *clip_id == id => {
                if play {
                    let clip = Arc::clone(clip);
                    self.play(&clip, Duration::ZERO);
                }
            }
            _ => {
                self.clip = None;
                if let Some(loader) = &mut self.loader {
                    let req = loader.request(self.library.abs_path(id));
                    self.pending = Some((req, id, play));
                }
            }
        }
    }

    fn play(&mut self, clip: &Clip, start: Duration) {
        if let Err(e) = self.preview.play(clip, start) {
            self.status = Some(e);
        }
    }

    fn toggle_play(&mut self) {
        if self.preview.is_playing() {
            self.preview.stop();
        } else if let Some(id) = self.selected {
            self.select(id, true);
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.visible.is_empty() {
            return;
        }
        let last = self.visible.len() - 1;
        let pos = match self
            .selected
            .and_then(|id| self.visible.iter().position(|&v| v == id))
        {
            Some(p) => p.saturating_add_signed(delta).min(last),
            None if delta < 0 => last,
            None => 0,
        };
        self.scroll_to_selected = true;
        self.select(self.visible[pos], true);
    }

    fn apply(&mut self, action: Action, frame: &eframe::Frame) {
        match action {
            Action::Scope(scope) => {
                self.scope = scope;
                self.visible_dirty = true;
            }
            Action::TagFilter(filter) => {
                self.tag_filter = filter;
                self.visible_dirty = true;
            }
            Action::Select { id, play } => self.select(id, play),
            Action::Drag(id) => {
                self.selected = Some(id);
                if let Err(e) = drag_out::start(frame, self.library.abs_path(id)) {
                    self.status = Some(e);
                }
            }
            Action::ToggleFavorite(id) => self.toggle_favorite(id),
            Action::Reveal(id) => {
                if let Err(e) = reveal(&self.library.abs_path(id)) {
                    self.status = Some(format!("Couldn't open the folder: {e}"));
                }
            }
            Action::Sort(key) => {
                if self.sort == key {
                    self.ascending = !self.ascending;
                } else {
                    self.sort = key;
                    self.ascending = true;
                }
                self.library.sort(&mut self.visible, self.sort, self.ascending);
                self.scroll_to_selected = true;
            }
            Action::TogglePlay => self.toggle_play(),
            Action::Shuffle => {
                let prev = match self.sort {
                    SortKey::Shuffle(seed) => seed,
                    _ => 0,
                };
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos() as u64);
                self.sort = SortKey::Shuffle(crate::library::mix(prev ^ now));
                self.library.sort(&mut self.visible, self.sort, self.ascending);
                // A new order is a fresh start: show its top, not the selection.
                self.scroll_to_top = true;
            }
            Action::ToggleLoop => {
                self.settings.loop_playback = !self.settings.loop_playback;
                self.preview.set_looping(self.settings.loop_playback);
                self.save_settings();
                // Carry on from where it is, in the new mode.
                if let (Some(pos), Some((id, clip))) = (self.preview.position(), &self.clip)
                    && self.selected == Some(*id)
                {
                    let clip = Arc::clone(clip);
                    self.play(&clip, pos);
                }
            }
            Action::PlayAt(t) => {
                if let Some((id, clip)) = &self.clip
                    && self.selected == Some(*id)
                {
                    let clip = Arc::clone(clip);
                    self.play(&clip, clip.duration.mul_f32(t.clamp(0.0, 1.0)));
                }
            }
            Action::RemovePlace(i) => self.remove_place(i),
        }
    }

    // ---- per-frame bookkeeping -----------------------------------------------

    fn poll_background(&mut self) {
        while let Some(event) = self.indexer.poll() {
            match event {
                IndexEvent::Ready(library) => self.install_library(*library),
                IndexEvent::Scanned { skipped } => {
                    self.scanning = false;
                    if skipped > 0 {
                        self.status = Some(format!(
                            "{} files or folders couldn't be read",
                            fmt_count(skipped)
                        ));
                    }
                }
                IndexEvent::Failed(msg) => {
                    self.scanning = false;
                    self.status = Some(msg);
                }
            }
        }

        while let Some(event) = self.analyzer.poll() {
            match event {
                AnalysisEvent::Tagged(tags) => {
                    self.library.set_tags(&tags);
                    self.visible_dirty = true;
                }
                AnalysisEvent::Progress { done, total } => self.analysis = Some((done, total)),
                AnalysisEvent::Finished => self.analysis = None,
                AnalysisEvent::Failed(msg) => self.status = Some(msg),
            }
        }

        let Some((req, result)) = self.loader.as_ref().and_then(Loader::poll) else {
            return;
        };
        let Some((pending_req, id, play)) = self.pending else {
            return;
        };
        if req != pending_req {
            return;
        }
        self.pending = None;
        match result {
            Ok(clip) => {
                if play {
                    self.play(&clip, Duration::ZERO);
                }
                self.clip = Some((id, clip));
            }
            Err(e) => self.status = Some(format!("Can't preview {}: {e}", self.library.file_name(id))),
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let search_focused = ctx.memory(|m| m.has_focus(search_id()));
        // Escape clears the search, but is left alone otherwise so it can
        // still close menus.
        let has_search = !self.search.is_empty();
        let (find, up, down, space, escape) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::COMMAND, Key::F),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                !search_focused && i.consume_key(Modifiers::NONE, Key::Space),
                has_search && i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if find {
            self.focus_search = true;
        }
        if up {
            self.move_selection(-1);
        }
        if down {
            self.move_selection(1);
        }
        if space {
            self.toggle_play();
        }
        if escape {
            self.search.clear();
            self.visible_dirty = true;
        }
    }

    fn handle_dropped_folders(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        for path in dropped {
            if path.is_dir() {
                self.add_place(path);
            } else {
                self.status = Some("Drop a folder (not a file) to add it to Places.".to_owned());
            }
        }
    }

    fn refresh_visible(&mut self) {
        if self.visible_dirty {
            self.visible_dirty = false;
            self.library.query(self.scope, &self.search, &mut self.visible);
            self.tag_counts = self.library.filter_tags(&mut self.visible, self.tag_filter);
            if (self.sort, self.ascending) != (SortKey::Name, true) {
                self.library.sort(&mut self.visible, self.sort, self.ascending);
            }
            let view = (self.scope, self.search.clone(), self.tag_filter);
            if self.analysis.is_some() && self.prioritized.as_ref() != Some(&view) {
                let n = self.visible.len().min(PRIORITIZE_VISIBLE);
                self.analyzer.prioritize(&self.visible[..n]);
                self.prioritized = Some(view);
            }
        }
    }

    fn schedule_repaint(&mut self, ctx: &egui::Context) {
        if self.preview.is_playing() {
            ctx.request_repaint_after(Duration::from_secs_f32(1.0 / PLAYHEAD_FPS));
        }
        if let Some(wait) = self.preview.release_if_idle() {
            ctx.request_repaint_after(wait);
        }
    }

    // ---- drawing -------------------------------------------------------------

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let count = if self.loaded {
                let n = self.visible.len();
                format!("{} {}", fmt_count(n), if n == 1 { "sample" } else { "samples" })
            } else {
                "Loading…".to_owned()
            };
            let right_w = if self.analysis.is_some() { 360.0 } else { 140.0 };
            let edit = TextEdit::singleline(&mut self.search)
                .id(search_id())
                .hint_text(SEARCH_HINT)
                .desired_width((ui.available_width() - right_w).max(80.0));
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
                if gear_button(ui).on_hover_text("Settings").clicked() {
                    self.settings_open = !self.settings_open;
                    if self.settings_open {
                        self.devices = crate::audio::output_devices();
                    }
                }
                ui.add_space(4.0);
                if let Some((done, total)) = self.analysis {
                    let label = if self.analysis_paused { "Resume" } else { "Pause" };
                    if ui.small_button(label).clicked() {
                        self.analysis_paused = !self.analysis_paused;
                        self.analyzer.set_paused(self.analysis_paused);
                    }
                    let text = format!("Analyzing {} / {}", fmt_count(done), fmt_count(total));
                    ui.label(egui::RichText::new(text).color(theme::DIM))
                        .on_hover_text(
                            "Listening to your samples to tag them. Runs once; later only new files.",
                        );
                    if !self.analysis_paused {
                        ui.add(egui::Spinner::new().size(10.0));
                    }
                    ui.add_space(8.0);
                }
                ui.label(egui::RichText::new(count).color(theme::DIM));
                if self.scanning && self.loaded {
                    ui.add(egui::Spinner::new().size(10.0))
                        .on_hover_text("Checking your folders for changes");
                }
            });
        });
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_open;
        let mut changed = false;
        let mut analyze_changed = false;
        let mut analyze_again = false;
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
                            .width(220.0)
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
        if changed || analyze_changed {
            self.save_settings();
        }
    }

    fn save_settings(&mut self) {
        if let Some(f) = &self.files
            && let Err(e) = settings::save(&f.settings, &self.settings)
        {
            self.status = Some(format!("Couldn't save your settings: {e}"));
        }
    }

    fn sidebar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let lib = &self.library;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;

                section(ui, "Library");
                let all = NavRow::plain("All", Some(lib.len()), self.scope == Scope::All);
                if all.show(ui).clicked() {
                    actions.push(Action::Scope(Scope::All));
                }
                for group in Group::ALL {
                    let row = NavRow::plain(
                        group.label(),
                        Some(lib.group_count(group) as usize),
                        self.scope == Scope::Group(group),
                    );
                    if row.show(ui).clicked() {
                        actions.push(Action::Scope(Scope::Group(group)));
                    }
                }
                for (kind, text) in [(Kind::Loop, "Loops"), (Kind::OneShot, "One Shots")] {
                    let row = NavRow::plain(
                        text,
                        Some(lib.kind_count(kind) as usize),
                        self.scope == Scope::Kind(kind),
                    );
                    if row.show(ui).clicked() {
                        actions.push(Action::Scope(Scope::Kind(kind)));
                    }
                }

                section(ui, "Places");
                for (i, root) in self.places.iter().enumerate() {
                    // The library may still be the previous one while a new place
                    // is being indexed.
                    if i < lib.roots().len() && lib.roots()[i] == *root {
                        let id = Id::unique(("place", root));
                        self.folder_tree(ui, lib.root_folder(i), id, Some((i, lib.is_online(i))), actions);
                    } else {
                        NavRow::plain(&display_name(root), None, false).dim().show(ui);
                    }
                }
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Drop a folder here to add it")
                        .color(theme::SECTION)
                        .small(),
                );
            });
    }

    /// One folder and, when expanded, its subfolders. `place` is set for the
    /// top level: (index in places, online).
    fn folder_tree(
        &self,
        ui: &mut Ui,
        folder: FolderId,
        id: Id,
        place: Option<(usize, bool)>,
        actions: &mut Vec<Action>,
    ) {
        let lib = &self.library;
        let f = lib.folder(folder);
        let selected = self.scope == Scope::Folder(folder);
        let offline = place.is_some_and(|(_, online)| !online);
        let text = if offline {
            format!("{} (offline)", f.name)
        } else {
            f.name.clone()
        };

        let row_actions = |resp: &egui::Response, actions: &mut Vec<Action>| {
            if resp.clicked() {
                actions.push(Action::Scope(Scope::Folder(folder)));
            }
            if let Some((index, _)) = place {
                resp.context_menu(|ui| {
                    if ui.button("Remove from Places").clicked() {
                        actions.push(Action::RemovePlace(index));
                    }
                });
            }
        };

        let row = NavRow {
            text: &text,
            count: None,
            selected,
            dimmed: offline,
        };
        if f.children.is_empty() {
            // Line up with folders that have an expand arrow.
            ui.horizontal(|ui| {
                ui.add_space(ui.spacing().icon_width + 2.0);
                let resp = row.show(ui);
                row_actions(&resp, actions);
            });
            return;
        }
        let state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
        let (_arrow, header, _body) = state.show_header(ui, |ui| row.show(ui)).body(|ui| {
            for &child in &f.children {
                let name = &lib.folder(child).name;
                self.folder_tree(ui, child, id.with(name), None, actions);
            }
        });
        row_actions(&header.inner, actions);
    }

    fn file_list(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if !self.loaded {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("Loading your library…").color(theme::DIM))
            });
            return;
        }
        if self.places.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new("Drag a sample folder onto this window to add it.").color(theme::DIM),
                );
            });
            return;
        }
        if self.library.is_empty() && !self.scanning {
            ui.centered_and_justified(|ui| {
                ui.label(egui::RichText::new("No audio files found in your places.").color(theme::DIM));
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
    fn tag_bar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let shuffled = matches!(self.sort, SortKey::Shuffle(_));
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(6, 5))
            .show(ui, |ui| {
                // The dice sit at the right; the chips wrap in what's left.
                let chips_w = (ui.available_width() - DIE_SIZE - 8.0).max(0.0);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(Vec2::new(chips_w, 0.0), |ui| self.tag_chips(ui, actions));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        let resp = die_button(ui, shuffled).on_hover_text("Shuffle the list");
                        if resp.clicked() {
                            actions.push(Action::Shuffle);
                        }
                    });
                });
            });
    }

    fn tag_chips(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let filter = self.tag_filter;
        let counts = &self.tag_counts;
        let add = ui.input(|i| i.modifiers.command || i.modifiers.shift);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            let resp = heart_chip(ui, counts.favorites(), filter.favorites).on_hover_text("Favorites only");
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
            ui.add_space(6.0);
            for c in Category::ALL {
                let (on, n) = (filter.has(c), counts.category(c));
                // Hide tags this listing doesn't have, unless chosen,
                // so a chosen chip can always be clicked off.
                if n == 0 && !on {
                    continue;
                }
                let resp = tag_chip(ui, c.label(), n, on, Sense::click()).on_hover_text(MULTI_HINT);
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

    fn list_header(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H + 2.0), Sense::hover());
        let name_rect = Rect::from_min_max(rect.min, Pos2::new(rect.max.x - SIZE_COL_W, rect.max.y));
        let size_rect = Rect::from_min_max(Pos2::new(rect.max.x - SIZE_COL_W, rect.min.y), rect.max);
        for (r, key, text, align) in [
            (name_rect, SortKey::Name, "Name", Align2::LEFT_CENTER),
            (size_rect, SortKey::Size, "Size", Align2::RIGHT_CENTER),
        ] {
            let resp = ui.interact(r, Id::unique(("sort", text)), Sense::click());
            let color = if resp.hovered() { theme::TEXT } else { theme::DIM };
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
        ui.painter()
            .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, theme::HOVER));
    }

    fn file_row(&self, ui: &mut Ui, id: SampleId, actions: &mut Vec<Action>) {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click_and_drag());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let selected = self.selected == Some(id);
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, CornerRadius::ZERO, theme::SELECTED);
        } else if resp.hovered() {
            painter.rect_filled(rect, CornerRadius::ZERO, theme::HOVER);
        }
        let text_color = if selected {
            theme::SELECTED_TEXT
        } else {
            theme::TEXT
        };
        let font = FontId::proportional(12.0);

        let mut x = rect.left() + 4.0;
        let heart_rect = Rect::from_center_size(Pos2::new(x + 6.0, rect.center().y), Vec2::new(14.0, ROW_H));
        let heart = ui.interact(heart_rect, ui.scope_id().with(("heart", id)), Sense::click());
        let hearted = self.library.is_favorite(id);
        let heart_color = match (hearted, heart.hovered(), selected) {
            (true, _, true) => Some(theme::SELECTED_TEXT),
            (true, _, false) => Some(theme::HEART),
            (false, true, _) => Some(theme::TEXT),
            (false, false, _) if resp.hovered() || selected => Some(theme::DIM),
            _ => None,
        };
        if let Some(color) = heart_color {
            draw_heart(ui.painter(), heart_rect.center(), 4.5, color, hearted);
        }
        let heart_text = if hearted {
            "Remove from favorites"
        } else {
            "Add to favorites"
        };
        let heart = heart.on_hover_text(heart_text);
        x += 16.0;
        let painter = ui.painter();

        let name_clip = Rect::from_min_max(
            Pos2::new(x, rect.top()),
            Pos2::new(rect.right() - SIZE_COL_W - 4.0, rect.bottom()),
        );
        painter.with_clip_rect(name_clip).text(
            Pos2::new(x, rect.center().y),
            Align2::LEFT_CENTER,
            self.library.file_name(id),
            font.clone(),
            text_color,
        );
        painter.text(
            Pos2::new(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            fmt_size(self.library.size(id)),
            font,
            if selected {
                theme::SELECTED_TEXT
            } else {
                theme::DIM
            },
        );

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

    fn bottom_bar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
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
            if let Some(id) = self.selected {
                for tag in tag_texts(&self.library, id) {
                    tag_chip(ui, &tag, 0, false, Sense::hover());
                }
            }
            // Messages live down here so they never shift the list around.
            if let Some(msg) = &self.status {
                let mut dismiss = false;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    dismiss = ui.small_button("×").on_hover_text("Dismiss").clicked();
                    let text = egui::RichText::new(msg).color(theme::PLAYHEAD).small();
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

    fn waveform(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(2), theme::WAVE_BG);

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
            painter.rect_filled(bar, CornerRadius::ZERO, theme::WAVE);
        }
        // Click or drag anywhere to play from there.
        let at = |x: f32| ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        if let Some(p) = resp.hover_pos()
            && !resp.dragged()
        {
            let x = p.x.round() + 0.5;
            painter.line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                Stroke::new(1.0, theme::DIM),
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
                Stroke::new(1.5, theme::PLAYHEAD),
            );
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_background();
        self.handle_dropped_folders(&ctx);
        self.handle_keys(&ctx);
        self.refresh_visible();

        let mut actions = Vec::new();
        let panel_frame = egui::Frame::new()
            .fill(theme::PANEL_BG)
            .inner_margin(egui::Margin::symmetric(8, 6));

        egui::Panel::top("top")
            .frame(panel_frame)
            .show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("bottom")
            .frame(panel_frame.inner_margin(egui::Margin::symmetric(8, 2)))
            .show(ui, |ui| self.bottom_bar(ui, &mut actions));
        egui::Panel::left("sidebar")
            .frame(panel_frame)
            .resizable(true)
            .default_size(190.0)
            .size_range(130.0..=400.0)
            .show(ui, |ui| self.sidebar(ui, &mut actions));
        egui::CentralPanel::no_frame().show(ui, |ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), CornerRadius::ZERO, theme::LIST_BG);
            self.file_list(ui, &mut actions);
        });

        if self.settings_open {
            self.settings_window(&ctx);
        }
        for action in actions {
            self.apply(action, frame);
        }
        // Actions may have changed the scope or selection; draw it now rather
        // than on the next input.
        if self.visible_dirty {
            ctx.request_repaint();
        }
        self.schedule_repaint(&ctx);
    }
}

// ---- small widgets -----------------------------------------------------------

struct NavRow<'a> {
    text: &'a str,
    count: Option<usize>,
    selected: bool,
    dimmed: bool,
}

impl<'a> NavRow<'a> {
    fn plain(text: &'a str, count: Option<usize>, selected: bool) -> Self {
        Self {
            text,
            count,
            selected,
            dimmed: false,
        }
    }

    fn dim(mut self) -> Self {
        self.dimmed = true;
        self
    }

    fn show(&self, ui: &mut Ui) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
        let painter = ui.painter();
        if self.selected {
            painter.rect_filled(rect, CornerRadius::same(2), theme::SELECTED);
        } else if resp.hovered() {
            painter.rect_filled(rect, CornerRadius::same(2), theme::HOVER);
        }
        let color = match (self.selected, self.dimmed) {
            (true, _) => theme::SELECTED_TEXT,
            (false, true) => theme::OFFLINE,
            (false, false) => theme::TEXT,
        };
        let x = rect.left() + 4.0;
        let font = FontId::proportional(12.0);
        let count_w = if let Some(n) = self.count {
            let r = painter.text(
                Pos2::new(rect.right() - 4.0, rect.center().y),
                Align2::RIGHT_CENTER,
                fmt_count(n),
                FontId::proportional(10.5),
                if self.selected {
                    theme::SELECTED_TEXT
                } else {
                    theme::SECTION
                },
            );
            r.width() + 8.0
        } else {
            0.0
        };
        let clip = Rect::from_min_max(
            Pos2::new(x, rect.top()),
            Pos2::new(rect.right() - count_w, rect.bottom()),
        );
        painter.with_clip_rect(clip).text(
            Pos2::new(x, rect.center().y),
            Align2::LEFT_CENTER,
            self.text,
            font,
            color,
        );
        resp
    }
}

/// A tag with its count ("Kick 1,203"), highlighted when chosen. A count of
/// 0 is left out, for chips like "Clear".
fn tag_chip(ui: &mut Ui, text: &str, count: u32, on: bool, sense: Sense) -> egui::Response {
    let font = FontId::proportional(11.0);
    let (fg, dim) = if on {
        (theme::SELECTED_TEXT, theme::SELECTED_TEXT)
    } else {
        (theme::TEXT, theme::DIM)
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(text, 0.0, egui::TextFormat::simple(font.clone(), fg));
    if count > 0 {
        job.append(
            &fmt_count(count as usize),
            5.0,
            egui::TextFormat::simple(font, dim),
        );
    }
    let galley = ui.painter().layout_job(job);
    let pad = Vec2::new(6.0, 2.0);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + 2.0 * pad, sense);
    if ui.is_rect_visible(rect) {
        let fill = match (on, resp.hovered() && sense.senses_click()) {
            (true, _) => theme::SELECTED,
            (false, true) => theme::TAG_HOVER,
            (false, false) => theme::TAG_BG,
        };
        ui.painter().rect_filled(rect, CornerRadius::same(3), fill);
        ui.painter().galley(rect.min + pad, galley, fg);
    }
    resp
}

const DIE_SIZE: f32 = 16.0;

/// A small cog.
fn gear_button(ui: &mut Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let color = if resp.hovered() { theme::TEXT } else { theme::DIM };
        let p = ui.painter();
        let c = rect.center();
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::TAU / 8.0;
            let dir = Vec2::angled(a);
            p.line_segment([c + dir * 4.5, c + dir * 7.5], Stroke::new(2.2, color));
        }
        p.circle_stroke(c, 4.5, Stroke::new(2.0, color));
    }
    resp
}

/// Play (triangle) or stop (square), dimmed when nothing is selected.
fn transport_button(ui: &mut Ui, playing: bool, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() && enabled {
            theme::TAG_HOVER
        } else {
            theme::TAG_BG
        };
        let color = if enabled { theme::TEXT } else { theme::OFFLINE };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(3), fill);
        let c = rect.center();
        if playing {
            p.rect_filled(
                Rect::from_center_size(c, Vec2::splat(7.0)),
                CornerRadius::ZERO,
                color,
            );
        } else {
            let pts = vec![
                c + Vec2::new(-3.0, -4.5),
                c + Vec2::new(-3.0, 4.5),
                c + Vec2::new(4.5, 0.0),
            ];
            p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
    }
    resp
}

/// Two arrows chasing each other round, lit while looping is on.
fn loop_button(ui: &mut Ui, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let (fill, color) = match (on, resp.hovered()) {
            (true, _) => (theme::SELECTED, theme::SELECTED_TEXT),
            (false, true) => (theme::TAG_HOVER, theme::TEXT),
            (false, false) => (theme::TAG_BG, theme::DIM),
        };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(3), fill);
        let c = rect.center();
        let stroke = Stroke::new(1.4, color);
        let (w, h) = (5.0, 3.0);
        // A rounded loop: top line going right, bottom line going left.
        p.line_segment([c + Vec2::new(-w, -h), c + Vec2::new(w, -h)], stroke);
        p.line_segment([c + Vec2::new(w, h), c + Vec2::new(-w, h)], stroke);
        p.line_segment([c + Vec2::new(-w, -h), c + Vec2::new(-w, 0.0)], stroke);
        p.line_segment([c + Vec2::new(w, h), c + Vec2::new(w, 0.0)], stroke);
        let tip = |at: Pos2, dir: f32| {
            vec![
                at + Vec2::new(-2.0 * dir, -2.2),
                at + Vec2::new(-2.0 * dir, 2.2),
                at + Vec2::new(1.6 * dir, 0.0),
            ]
        };
        p.add(egui::Shape::convex_polygon(
            tip(c + Vec2::new(w, -h), 1.0),
            color,
            Stroke::NONE,
        ));
        p.add(egui::Shape::convex_polygon(
            tip(c + Vec2::new(-w, h), -1.0),
            color,
            Stroke::NONE,
        ));
    }
    resp
}

/// A heart centred on `c`, `r` wide each side; outlined unless `filled`.
fn draw_heart(p: &egui::Painter, c: Pos2, r: f32, color: Color32, filled: bool) {
    // The classic heart curve, sampled; y points down on screen.
    let pts: Vec<Pos2> = (0..32)
        .map(|i| {
            let t = i as f32 / 32.0 * std::f32::consts::TAU;
            let x = 16.0 * t.sin().powi(3);
            let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
            c + Vec2::new(x, -y - 2.0) * (r / 16.0)
        })
        .collect();
    if filled {
        // Not convex: fill as a fan of triangles from the centre.
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(c, color);
        for &q in &pts {
            mesh.colored_vertex(q, color);
        }
        let n = pts.len() as u32;
        for i in 0..n {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
        }
        p.add(mesh);
    } else {
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.2, color)));
    }
}

/// The favorites filter chip: a heart and how many favorites it would show.
fn heart_chip(ui: &mut Ui, count: u32, on: bool) -> egui::Response {
    let font = FontId::proportional(11.0);
    let text = if count > 0 {
        fmt_count(count as usize)
    } else {
        String::new()
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text, font, if on { theme::SELECTED_TEXT } else { theme::DIM });
    let w = 22.0
        + if galley.size().x > 0.0 {
            galley.size().x + 4.0
        } else {
            0.0
        };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = match (on, resp.hovered()) {
            (true, _) => theme::SELECTED,
            (false, true) => theme::TAG_HOVER,
            (false, false) => theme::TAG_BG,
        };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(3), fill);
        let heart = if on { theme::SELECTED_TEXT } else { theme::HEART };
        draw_heart(
            p,
            Pos2::new(rect.left() + 11.0, rect.center().y),
            5.0,
            heart,
            true,
        );
        p.galley(
            Pos2::new(rect.left() + 20.0, rect.center().y - galley.size().y / 2.0),
            galley,
            theme::DIM,
        );
    }
    resp
}

/// A die face, lit while the list is shuffled.
fn die_button(ui: &mut Ui, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(DIE_SIZE), Sense::click());
    if ui.is_rect_visible(rect) {
        let (fill, pip) = match (on, resp.hovered()) {
            (true, _) => (theme::SELECTED, theme::SELECTED_TEXT),
            (false, true) => (theme::TAG_HOVER, theme::TEXT),
            (false, false) => (theme::TAG_BG, theme::TEXT),
        };
        let p = ui.painter();
        p.rect_filled(rect.shrink(1.0), CornerRadius::same(3), fill);
        let c = rect.center();
        let d = DIE_SIZE * 0.24;
        for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (0.0, 0.0), (-1.0, 1.0), (1.0, 1.0)] {
            p.circle_filled(c + Vec2::new(dx * d, dy * d), 1.4, pip);
        }
    }
    resp
}

fn sort_arrow(painter: &egui::Painter, center: Pos2, ascending: bool, color: Color32) {
    let (w, h) = (3.5, 2.5);
    let dir = if ascending { -1.0 } else { 1.0 };
    let points = vec![
        Pos2::new(center.x - w, center.y - dir * h),
        Pos2::new(center.x + w, center.y - dir * h),
        Pos2::new(center.x, center.y + dir * h),
    ];
    painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(egui::RichText::new(title).color(theme::SECTION).size(11.0));
    ui.add_space(3.0);
}

fn search_id() -> Id {
    Id::unique("search")
}

fn tag_texts(lib: &Library, id: SampleId) -> Vec<String> {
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

fn apply_style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(|style| {
        style.visuals.panel_fill = theme::PANEL_BG;
        style.visuals.window_fill = theme::PANEL_BG;
        style.visuals.extreme_bg_color = theme::LIST_BG;
        style.visuals.override_text_color = Some(theme::TEXT);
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

#[cfg(target_os = "macos")]
const SEARCH_HINT: &str = "Search (Cmd+F)";
#[cfg(not(target_os = "macos"))]
const SEARCH_HINT: &str = "Search (Ctrl+F)";

#[cfg(target_os = "macos")]
const MULTI_HINT: &str = "Cmd-click to pick several";
#[cfg(not(target_os = "macos"))]
const MULTI_HINT: &str = "Ctrl-click to pick several";

#[cfg(target_os = "macos")]
const REVEAL_LABEL: &str = "Show in Finder";
#[cfg(target_os = "windows")]
const REVEAL_LABEL: &str = "Show in Explorer";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const REVEAL_LABEL: &str = "Open Containing Folder";

/// Shows the file in the system file manager.
fn reveal(path: &Path) -> std::io::Result<()> {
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

/// "1,234".
fn fmt_count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// File sizes the way Ableton shows them: "85 KB", "1.2 MB".
fn fmt_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    if bytes >= 10 * MB {
        format!("{} MB", bytes / MB)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else {
        format!("{} KB", bytes.div_ceil(KB))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_sizes() {
        assert_eq!(fmt_count(0), "0");
        assert_eq!(fmt_count(999), "999");
        assert_eq!(fmt_count(1000), "1,000");
        assert_eq!(fmt_count(155_212), "155,212");
        assert_eq!(fmt_size(0), "0 KB");
        assert_eq!(fmt_size(85 * 1024), "85 KB");
        assert_eq!(fmt_size(1), "1 KB");
        assert_eq!(fmt_size(1536 * 1024), "1.5 MB");
        assert_eq!(fmt_size(40 * 1024 * 1024), "40 MB");
    }
}
