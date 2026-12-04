//! The window: sidebar, file list, tags and waveform, in the spirit of
//! Ableton's browser.
//!
//! Drawing never touches the disk. Indexing and decoding run on background
//! threads that wake the UI when they have something; with nothing playing
//! and no input, the app does no work at all.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    self, Align2, CornerRadius, FontId, Id, Key, Modifiers, Pos2, Rect, Sense, Stroke, TextEdit, Ui, Vec2,
    collapsing_header::CollapsingState,
};

use crate::analysis::{AnalysisEvent, Analyzer, WorkItem};
use crate::audio::{Clip, Loader, Preview};
use crate::library::naming::{Category, Group, Kind, tags_for};
use crate::library::scan::{IndexEvent, Indexer};
use crate::library::{FolderId, Library, SampleId, Scope, SortKey, TagCounts, TagFilter, display_name};
use crate::store;
use crate::store::favorites::Favorites;
use crate::store::settings::{self, Settings};

const ROW_H: f32 = 18.0;
const SIZE_COL_W: f32 = 72.0;
const PLAYHEAD_FPS: f32 = 30.0;
/// Visible rows sent to the front of the analysis queue when the view changes.
const PRIORITIZE_VISIBLE: usize = 500;
/// Narrower windows get the slim layout: no sidebar, no Size column.
const SLIM_BELOW: f32 = 600.0;

mod bottom_bar;
mod drag_out;
mod format;
mod frame;
mod list;
mod platform;
mod sidebar;
mod theme;
mod top_bar;
mod widen;
mod widgets;

use format::{fmt_count, fmt_size};
use platform::{REVEAL_LABEL, reveal};
use theme::apply_style;
use widgets::*;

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
    /// Keep the window above other apps, or stop.
    TogglePin,
    /// Widen the slim window so the sidebar shows.
    Widen,
    /// Back to the width from before `Widen`.
    Narrow,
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
    /// Narrow window: the slim layout this frame.
    slim: bool,
    /// After the edge tab widened the window: its left edge and width before.
    narrow: Option<(f32, f32)>,
    /// How wide the edge tab makes the window.
    wide_w: f32,
    /// Output devices, listed when the Settings window opens.
    devices: Vec<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, extra_places: Vec<PathBuf>) -> Self {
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
        apply_style(&cc.egui_ctx, settings.theme);
        if settings.borderless {
            frame::apply_borderless(&cc.egui_ctx, true);
        }
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::WindowLevel(window_level(settings.pin)));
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
            slim: false,
            narrow: None,
            wide_w: widen::WIDE_W,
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

    fn apply(&mut self, action: Action, ctx: &egui::Context, frame: &eframe::Frame) {
        match action {
            Action::Scope(scope) => {
                self.scope = scope;
                self.visible_dirty = true;
            }
            Action::TagFilter(filter) => {
                (self.sort, self.ascending) =
                    sort_after_filter(self.tag_filter, filter, (self.sort, self.ascending));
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
            Action::TogglePin => {
                self.settings.pin = !self.settings.pin;
                ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(window_level(
                    self.settings.pin,
                )));
                self.save_settings();
            }
            Action::Widen => self.widen(ctx),
            Action::Narrow => self.narrow(ctx),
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

    fn save_settings(&mut self) {
        if let Some(f) = &self.files
            && let Err(e) = settings::save(&f.settings, &self.settings)
        {
            self.status = Some(format!("Couldn't save your settings: {e}"));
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

        self.slim = is_slim(ui.available_width());
        let mut actions = Vec::new();
        let panel_frame = egui::Frame::new()
            .fill(theme::pal().panel_bg)
            .inner_margin(egui::Margin::symmetric(8, 6));

        egui::Panel::top("top")
            .frame(panel_frame)
            .show(ui, |ui| self.top_bar(ui, &mut actions));
        egui::Panel::bottom("bottom")
            .frame(panel_frame.inner_margin(egui::Margin::symmetric(8, 2)))
            .show(ui, |ui| self.bottom_bar(ui, &mut actions));
        if !self.slim {
            egui::Panel::left("sidebar")
                .frame(panel_frame)
                .resizable(true)
                .default_size(190.0)
                .size_range(130.0..=400.0)
                .show(ui, |ui| self.sidebar(ui, &mut actions));
        }
        let list = egui::CentralPanel::no_frame().show(ui, |ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), CornerRadius::ZERO, theme::pal().list_bg);
            self.file_list(ui, &mut actions);
        });
        self.widen_tab(&ctx, list.response.rect, &mut actions);
        self.resize_edges(&ctx);

        if self.settings_open {
            self.settings_window(&ctx);
        }
        for action in actions {
            self.apply(action, &ctx, frame);
        }
        // Actions may have changed the scope or selection; draw it now rather
        // than on the next input.
        if self.visible_dirty {
            ctx.request_repaint();
        }
        self.schedule_repaint(&ctx);
    }
}

fn is_slim(width: f32) -> bool {
    width < SLIM_BELOW
}

/// How the window sits among other apps' windows.
/// The order after the tag filter changes: picking a key lists the surest
/// matches first; clearing it goes back to names if still surest-first.
fn sort_after_filter(old: TagFilter, new: TagFilter, sort: (SortKey, bool)) -> (SortKey, bool) {
    match (old.key, new.key) {
        (None, Some(_)) => (SortKey::Sure, true),
        (Some(_), None) if sort.0 == SortKey::Sure => (SortKey::Name, true),
        _ => sort,
    }
}

fn window_level(pin: bool) -> egui::WindowLevel {
    if pin {
        egui::WindowLevel::AlwaysOnTop
    } else {
        egui::WindowLevel::Normal
    }
}

fn search_id() -> Id {
    Id::unique("search")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_a_key_sorts_surest_first() {
        use crate::library::naming::{Key, Mode};
        let none = TagFilter::default();
        let with_key = |pitch, mode| {
            let mut f = none;
            f.key = Some(Key { pitch, mode });
            f
        };
        let (am, c) = (with_key(9, Mode::Minor), with_key(0, Mode::Major));
        assert_eq!(
            sort_after_filter(none, am, (SortKey::Name, true)),
            (SortKey::Sure, true)
        );
        assert_eq!(
            sort_after_filter(none, am, (SortKey::Size, false)),
            (SortKey::Sure, true)
        );
        // Another key keeps whatever order the user chose since.
        assert_eq!(
            sort_after_filter(am, c, (SortKey::Size, false)),
            (SortKey::Size, false)
        );
        assert_eq!(
            sort_after_filter(am, c, (SortKey::Sure, true)),
            (SortKey::Sure, true)
        );
        // Clearing the key leaves surest-first for names.
        assert_eq!(
            sort_after_filter(am, none, (SortKey::Sure, true)),
            (SortKey::Name, true)
        );
        assert_eq!(
            sort_after_filter(am, none, (SortKey::Size, false)),
            (SortKey::Size, false)
        );
        // Other chips don't touch the order.
        let mut loops = none;
        loops.kind = Some(Kind::Loop);
        assert_eq!(
            sort_after_filter(none, loops, (SortKey::Size, false)),
            (SortKey::Size, false)
        );
    }

    #[test]
    fn window_level_follows_pin() {
        assert_eq!(window_level(true), egui::WindowLevel::AlwaysOnTop);
        assert_eq!(window_level(false), egui::WindowLevel::Normal);
    }

    #[test]
    fn shorten_cuts_long_names() {
        assert_eq!(top_bar::shorten("Kicks", 16), "Kicks");
        assert_eq!(top_bar::shorten("Very Long Folder Name", 8), "Very Lo…");
        assert_eq!(top_bar::shorten("ÄÖÜäöüßé", 4), "ÄÖÜ…");
    }

    #[test]
    fn slim_below_600() {
        assert!(is_slim(260.0));
        assert!(is_slim(599.0));
        assert!(!is_slim(600.0));
        assert!(!is_slim(960.0));
    }

    #[test]
    fn scope_label_names_the_view() {
        use crate::library::Entry;
        let entry = |rel: &str| Entry {
            root: 0,
            rel_path: rel.into(),
            size: 1,
            mtime: 0,
        };
        let lib = Library::build(vec!["/r".into()], vec![true], vec![entry("Kicks/a.wav")]);
        assert_eq!(sidebar::scope_label(&lib, Scope::All), "All");
        assert_eq!(sidebar::scope_label(&lib, Scope::Group(Group::Drums)), "Drums");
        assert_eq!(sidebar::scope_label(&lib, Scope::Kind(Kind::Loop)), "Loops");
        assert_eq!(
            sidebar::scope_label(&lib, Scope::Kind(Kind::OneShot)),
            "One Shots"
        );
        let kicks = lib.folder(lib.root_folder(0)).children[0];
        assert_eq!(sidebar::scope_label(&lib, Scope::Folder(kicks)), "Kicks");
    }
}
