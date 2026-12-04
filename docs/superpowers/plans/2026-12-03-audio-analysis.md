# Audio Analysis, Multiple Tags, Shuffle and Settings Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** cratedig listens to every sample offline, in the background, and files it under the right kind, categories, BPM, key and note. Samples can carry several categories, a dice button shuffles the list, and a Settings window picks the output device.

**Architecture:** A new `src/analysis/` module decodes each file to mono (first 30 s), extracts a 24-number feature vector, and runs `bpm-key` on loop candidates. A coordinator thread caches results in `analysis.bin`, fits a per-category diagonal Gaussian on samples whose names are clear, combines rules + model + name evidence into final `Tags`, and sends them to the UI in batches. The UI swaps the tags into the `Library` in place.

**Tech Stack:** Rust 2024, egui/eframe 0.38, symphonia 0.6, rodio 0.23 (and its re-exported `cpal`), new: `bpm-key = { version = "0.1", default-features = false }` (brings `realfft`, `ebur128`; we add `realfft` as a direct dependency for our own FFTs).

**Spec:** `docs/superpowers/specs/2026-12-03-audio-analysis-design.md`

## Global Constraints

- No network, no AI/ML models or model files, no C/C++ dependencies; only MIT/Apache-compatible pure-Rust crates.
- Must build and run on macOS, Windows and Linux.
- `cargo fmt`, `cargo clippy --all-targets` with zero warnings, `cargo test` green after every task.
- Nothing heavy on the UI thread; no repaint when idle; 0% CPU once analysis is done.
- Analysis decodes at most the first **30 s** of a file, mixed to mono.
- Worker threads: `max(1, available_parallelism / 2)`.
- Feature vector: **24** values; stored quantized to one byte each.
- Learned model only for categories with **≥ 40** name-labelled examples.
- Loop BPM snapping: snap to the whole-bar tempo (4/4, 1–32 bars) when within **2 %**; tempo range **70–180** BPM.
- Data files live in `store::data_dir()`: new `analysis.bin`, `settings.txt`.
- Accuracy targets (ignored eval test, owner's library, audio only vs file-name labels, where rules don't abstain): drums + 808-vs-bass **≥ 90 %**, loop vs one-shot **≥ 95 %**, BPM within **2 %** on **≥ 90 %** of name-BPM loops.
- Deviation from the spec, for simplicity: a selected, not-yet-analyzed sample jumps to the front of the queue (`Analyzer::prioritize`) instead of reusing the preview's decode; decoding a short sample twice costs a few ms.
- Owner's calls from the spec: file name or parent-folder category words win; kind and BPM words at any level win; key from file name/parent wins; audio never adds a category incompatible with a name category.

## Review Focus

1. **Unreadable, empty, silent or 2 ms files** — expected: analysis records "nothing to say" (rules abstain, no BPM/key), never NaN, never a crash; the sample keeps its name tags. (Task 4, Task 5 tests.)
2. **Library rebuilt mid-analysis** (rescan finds a new file, or a Place is added/removed) — expected: results for old sample ids are dropped, analysis restarts on the new library reusing the cache. (Task 9 test.)
3. **A Place goes offline** (SSD unplugged) — expected: its cached analysis stays in `analysis.bin` and is applied to its cached entries; missing files are skipped quietly, not reported per file. (Task 8, Task 9 tests.)
4. **Saved output device no longer exists** — expected: play on the system default and say so once in the status line. (Task 3 test.)
5. **Very long or huge files** (1-hour WAV, 200 MB MP3) — expected: only 30 s decoded, memory per worker bounded. (Task 4 test.)

---

## File Structure

- `src/naming.rs` — modify: `CategorySet`; `NameTags` (raw name evidence); `tags_for` built on it.
- `src/library.rs` — modify: tags as sets, per-sample `mtime`, `set_tags` batch update + recount, `SortKey::Shuffle`.
- `src/settings.rs` — create: `Settings` load/save (`settings.txt`).
- `src/audio.rs` — modify: `decode_mono`, output-device listing/selection in `Preview`.
- `src/analysis/mod.rs` — create: `Analyzer` (coordinator + worker pool, events, pause, priority).
- `src/analysis/features.rs` — create: `Features`, `extract`, YIN, onsets.
- `src/analysis/classify.rs` — create: rules, `Model`, `combine`.
- `src/analysis/tempo.rs` — create: `bpm-key` wrapper, bar snapping, note from f0.
- `src/analysis/cache.rs` — create: `analysis.bin`.
- `src/analysis/eval.rs` — create: ignored evaluation + timing test.
- `src/app.rs` — modify: dice, settings window, analysis progress/pause, tag display.

---

### Task 1: Categories as a set

**Files:**
- Modify: `src/naming.rs`, `src/library.rs`, `src/app.rs` (`tag_texts`, tag bar unaffected)
- Test: unit tests in `src/naming.rs`, `src/library.rs`

**Interfaces:**
- Produces (naming.rs):
  - `#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)] pub struct CategorySet(u32)` with `const fn empty()`, `const fn contains(self, Category) -> bool`, `fn insert(&mut self, Category)`, `const fn is_empty(self) -> bool`, `const fn bits(self) -> u32`, `fn iter(self) -> impl Iterator<Item = Category>` (in `Category::ALL` order), `const fn intersects(self, other) -> bool`.
  - `Tags { kind: Kind, primary: Option<Category>, categories: CategorySet, bpm: Option<u16>, key: Option<Key> }` — `primary` is the tag shown first; it is always in `categories`.
  - `pub struct NameTags { pub near: CategorySet, pub far: CategorySet, pub best: Option<Category>, pub kind: Kind, pub bpm: Option<u16>, pub bpm_in_file: bool, pub key: Option<Key> }` and `pub fn name_tags(rel_path: &str) -> NameTags`.
    - `near`: categories with a STRONG or MEDIUM word at depth 0 or 1; `far`: everything else that scored. `best`: today's `best_category`. `kind`: only from loop/one-shot words (no defaults). `bpm`: as today (the bare-number rule applies when `kind == Loop`).
  - `pub fn names_only(n: &NameTags) -> Tags` — today's behaviour: kind defaults (bpm ⇒ Loop, drum hit ⇒ OneShot), `primary = best`, `categories = near`, or `far`'s best when `near` is empty.
  - `pub fn tags_for(rel_path) -> Tags` = `names_only(&name_tags(rel_path))`.
- Produces (library.rs): `TagFilter::category_ok` uses `categories.intersects`; counts add 1 per category; `group_count` counts a sample once per group it touches.

- [ ] **Step 1: Write failing tests**
  - naming: `name_tags("Drums/Snare Clap 03.wav").near` contains Snare and Clap; `tags_for("Kicks/Kick 01.wav").primary == Some(Kick)`; `name_tags("Pack/Kicks/x.wav").near` contains Kick (parent folder); `name_tags("Kick Pack/Hits/x.wav")` has Kick in `far`, not `near`; `CategorySet` insert/contains/iter order.
  - library: a `"Pack/Snare Clap.wav"` entry appears for `TagFilter` Snare and for Clap; `TagCounts` counts it under both; `group_count(Drums)` counts it once.
- [ ] **Step 2:** `cargo test` — new tests fail to compile/fail.
- [ ] **Step 3:** Implement the interfaces above; update every `tags.category` use (`library.rs` build counts, `Scope::Group`, `filter_tags`; `app.rs::tag_texts` lists `primary` first then the rest).
- [ ] **Step 4:** `cargo test && cargo clippy --all-targets` — all pass, zero warnings.
- [ ] **Step 5:** Commit `Let samples carry several categories`.

### Task 2: Dice (shuffle)

**Files:**
- Modify: `src/library.rs`, `src/app.rs`

**Interfaces:**
- Produces: `SortKey::Shuffle(u64)`; `Library::sort` orders by `mix(id as u64 ^ seed)` (splitmix64 finalizer), ties by name rank. `ascending` is ignored for `Shuffle`.
- App: a die icon (rounded square + pips, painter-drawn, ~14 px) right-aligned in the tag-chip row; click → `Action::Sort(SortKey::Shuffle(seed))` with `seed` from `SystemTime::now()` nanos mixed with the previous seed; header shows no arrow while shuffled; clicking Name/Size returns to normal sorting (existing toggle logic must treat `Shuffle` as "different key").

- [ ] **Step 1: Write failing test** `shuffle_is_stable_and_seeded`: same seed ⇒ identical order twice; different seeds ⇒ different order (on the 7-sample test library, with seeds 1 and 2); result is a permutation of the input.
- [ ] **Step 2:** `cargo test shuffle` fails.
- [ ] **Step 3:** Implement sort + UI.
- [ ] **Step 4:** `cargo test && cargo clippy --all-targets` pass. Run the app, click the die twice: order changes each click, arrow keys follow the shuffled order, clicking "Name" restores A–Z.
- [ ] **Step 5:** Commit `Add a dice button that shuffles the list`.

### Task 2b: Bottom bar — drop Preview toggle, add transport (owner request)

- Remove `auto_preview` field + "Preview" button; selecting always plays (current default).
- Bottom bar row: painter-drawn play/stop button (triangle / square, reflects `preview.is_playing()`) → `toggle_play`; then tag chips (`tag_texts`) styled like the tag bar's chips; status message stays right-aligned.
- No new test (UI only); verify by running: click play/stop, Space still works, arrows still auto-play.
- Commit `Replace the Preview toggle with a play/stop button`.

### Task 3: Settings and output device

**Files:**
- Create: `src/settings.rs`
- Modify: `src/audio.rs` (`Preview`), `src/app.rs`, `src/main.rs` (mod)

**Interfaces:**
- Produces (settings.rs): `#[derive(Clone, Debug, PartialEq, Eq)] pub struct Settings { pub output_device: Option<String>, pub analyze: bool }` (default: `None`, `true`); `pub fn load(path: &Path) -> io::Result<Settings>` (missing file ⇒ default; unknown keys ignored); `pub fn save(path: &Path, s: &Settings) -> io::Result<()>` via `store::write_atomic`. Format: lines `output_device=<name>` (absent = default), `analyze=true|false`.
- Produces (audio.rs): `pub fn output_devices() -> Vec<String>` (names from `rodio::cpal::default_host().output_devices()`, deduplicated, sorted); `pub fn pick_device<'a>(available: &'a [String], wanted: Option<&str>) -> Result<Option<&'a str>, String>` — `Ok(None)` = default, `Err(msg)` when `wanted` is missing (caller falls back to default and shows `msg` once); `Preview::set_device(&mut self, name: Option<String>)` drops the open output so the next `play` opens the new one. `play` opens via `DeviceSinkBuilder::from_device` when a name is set.
- App: gear button (painter-drawn) at the right of the top bar opens an `egui::Window` "Settings" with: Output device `ComboBox` ("System default" + `output_devices()`, listed when the window opens), "Analyze audio" checkbox, "Analyze again" button (wired in Task 9; until then disabled). Changes save immediately.

- [ ] **Step 1: Write failing tests** `settings_round_trip` (save then load equals), `settings_missing_file_is_default`, `settings_ignores_unknown_lines`, `pick_device_falls_back` (`pick_device(&["A".into()], Some("B"))` is `Err`, `Some("A")` ⇒ `Ok(Some("A"))`, `None` ⇒ `Ok(None)`).
- [ ] **Step 2:** `cargo test settings pick_device` fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests + clippy pass. Run the app: Settings lists the Mac's outputs; choosing one plays previews there; restart keeps the choice.
- [ ] **Step 5:** Commit `Add a Settings window with output device choice`.

### Task 4: Feature extraction

**Files:**
- Create: `src/analysis/mod.rs` (module declarations only for now), `src/analysis/features.rs`
- Modify: `src/audio.rs`, `src/main.rs`, `Cargo.toml` (`realfft = "3"`)

**Interfaces:**
- Produces (audio.rs): `pub fn decode_mono(path: &Path, max: Duration) -> Result<(Vec<f32>, u32), String>` — shares the probe/decode loop with `decode` (refactor into one internal function taking a sample limit and a downmix flag); stops reading after `max`.
- Produces (features.rs): `pub const FEATURE_COUNT: usize = 24;` and
  ```rust
  #[derive(Clone, Copy, Debug, Default, PartialEq)]
  pub struct Features {
      pub duration_s: f32, pub attack_s: f32, pub decay_s: f32, pub tail_silence: f32,
      pub rms_db: f32, pub peak_db: f32,
      pub band: [f32; 5],          // energy share: <60, 60–250, 250–1k, 1k–5k, >5k Hz; sums to 1 (or all 0)
      pub centroid_hz: f32, pub rolloff_hz: f32, pub flatness: f32, pub flux: f32, pub zcr: f32,
      pub f0_hz: f32, pub pitch_clarity: f32, pub pitch_drop_st: f32,
      pub onset_count: f32, pub onset_rate: f32, pub onset_regularity: f32, pub level_evenness: f32,
      pub loop_fit: f32,           // 0..1: how close duration_s is to a whole number of 4/4 bars at 70–180 BPM
  }
  ```
  with `pub fn to_array(&self) -> [f32; FEATURE_COUNT]` / `from_array` (fixed field order as declared), and `pub fn extract(mono: &[f32], rate: u32) -> Features`.
  - Frames: 2048-sample Hann window, hop 512, via `realfft`. YIN f0 (50–2000 Hz) on the first 500 ms after the attack; `pitch_drop_st` = semitones f0 falls over the first 150 ms (kicks/808s). Onsets: spectral-flux peaks above an adaptive threshold. Silence = below −60 dBFS. Every field finite; empty or silent input ⇒ `Features::default()` with `duration_s` set.

- [ ] **Step 1: Write failing tests** (signals synthesized in-test at 44.1 kHz):
  - `kick_like`: 300 ms sine sweeping 150→50 Hz with exponential decay ⇒ `band[0] + band[1] > 0.8`, `pitch_drop_st > 6`, `attack_s < 0.01`.
  - `hat_like`: 80 ms white noise high-passed above 6 kHz (simple one-pole), decay ⇒ `band[4] > 0.7`, `flatness > 0.3`, `duration_s < 0.1`.
  - `bass_808`: 1.5 s 55 Hz sine, slow decay ⇒ `|f0_hz - 55| < 3`, `pitch_clarity > 0.8`.
  - `click_loop`: 4 bars at 120 BPM (8 s) of 5 ms clicks on every beat ⇒ `onset_count` 16 ± 1, `onset_regularity > 0.8`, `loop_fit > 0.9`.
  - `silence_and_empty`: zeros and `&[]` ⇒ all fields finite, `onset_count == 0`.
  - `decode_mono_caps_length`: a 40 s mono WAV written in-test (reuse `write_wav` helper from `audio.rs` tests, made `pub(crate)` under `cfg(test)`) decodes to exactly 30 s of samples.
- [ ] **Step 2:** `cargo test features decode_mono` fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests + clippy pass.
- [ ] **Step 5:** Commit `Extract audio features from samples`.

### Task 5: Rules, learned model, combining with names

**Files:**
- Create: `src/analysis/classify.rs`

**Interfaces:**
- Consumes: `Features` (Task 4), `NameTags`, `CategorySet`, `Tags`, `Kind`, `Key` (Task 1).
- Produces:
  - `pub struct AudioResult { pub features: Features, pub bpm: Option<f32>, pub key: Option<Key>, pub note: Option<u8> }` (`note` = pitch class 0..12 of a tonal one-shot).
  - `pub fn rule_scores(f: &Features) -> [f32; 17]` — 0..1 per category, indexed `Category as usize`; 0 for categories rules don't cover (Synth, Keys, Guitar, Strings, Brass) and when unsure.
  - `pub fn rule_kind(f: &Features) -> (Kind, f32)` — kind + confidence 0..1; `Unknown` when unsure.
  - `pub struct Model` with `pub fn fit<'a>(examples: impl IntoIterator<Item = (&'a Features, CategorySet)>) -> Model` (standardize features over all examples; per category with ≥ 40 examples: mean + variance per feature, variance floored at 1e-3 of the standardized scale) and `pub fn probs(&self, f: &Features) -> [Option<f32>; 17]` (softmax over modelled categories' log-likelihoods; `None` = not modelled).
  - `pub fn combine(name: &NameTags, audio: Option<&AudioResult>, model: Option<&Model>) -> Tags`:
    - audio score per category = `rule` if not modelled, else `0.4 * rule + 0.6 * prob` (prob counts only for modelled; rules-abstained categories use prob alone).
    - categories = `name.near` ∪ {audio best if score ≥ 0.6} ∪ {audio runner-up if ≥ 0.5 and ≥ 0.8 × best}, dropping audio categories incompatible with any `name.near` category; if still empty, `name.far`'s best. Compatible families: {Snare, Clap, Percussion, Tom}, {Kick, Bass808}, {Bass808, Bass}, {HiHat, Cymbal, Percussion}, {Synth, Keys, Pad}, {Fx, Synth, Pad}, {Vocal, Fx}; a category is compatible with itself.
    - primary = `name.best` if it's in `near`, else the highest-scoring audio category, else `far`'s best.
    - kind = `name.kind` if not Unknown, else `rule_kind` if confidence ≥ 0.6, else the `names_only` default.
    - bpm = `name.bpm` if any, else `audio.bpm` rounded when kind is Loop. key = `name.key`, else `audio.key` (Loop and tonal), else `audio.note` as `Key { pitch, mode: Unspecified }` for tonal one-shots.
    - `audio == None` ⇒ exactly `names_only(name)`.

- [ ] **Step 1: Write failing tests:**
  - `rules_on_synth_signals`: features of the Task 4 kick/hat/808 signals score Kick/HiHat/Bass808 highest and ≥ 0.6; the click loop gives `rule_kind == Loop` with confidence ≥ 0.6.
  - `rules_abstain_on_silence`: `rule_scores(&Features::default())` all 0; kind Unknown.
  - `model_learns_two_clusters`: 50 synthetic feature vectors around two centres labelled Kick/Snare ⇒ a point near the Kick centre gets Kick prob > 0.9; a category with 39 examples is `None`; zero-variance feature doesn't produce NaN.
  - `names_win_and_tags_union`: `"Kicks/Kick 1.wav"` + audio that says HiHat ⇒ categories == {Kick}; `"Unsorted/thing.wav"` + audio Snare 0.7, Clap 0.6 ⇒ {Snare, Clap}, primary Snare; `"Snares/x.wav"` + audio Clap 0.7 ⇒ {Snare, Clap}, primary Snare; `combine(n, None, None) == names_only(n)`.
  - `kind_and_bpm_precedence`: `"Loops 140 BPM/x.wav"` + audio bpm 92.0 ⇒ kind Loop, bpm 140; `"misc/x.wav"` + loop audio bpm 121.6 ⇒ bpm 122.
- [ ] **Step 2:** `cargo test classify` fails.
- [ ] **Step 3:** Implement (rule thresholds are the builder's; Task 10 tunes them).
- [ ] **Step 4:** Tests + clippy pass.
- [ ] **Step 5:** Commit `Classify samples from audio features and names`.

### Task 6: Tempo, key and note

**Files:**
- Create: `src/analysis/tempo.rs`
- Modify: `Cargo.toml` (`bpm-key = { version = "0.1", default-features = false }`)

**Interfaces:**
- Produces:
  - `pub fn tempo_and_key(mono: &[f32], rate: u32) -> (Option<f32>, Option<(Key, f32)>)` — `bpm_key::analyze` with `Config::builder().only([Analysis::Tempo, Analysis::Key])`; key returned with its `margin`; map `bpm_key` tonic/mode to `naming::Key` (`Mode::Major/Minor`).
  - `pub fn snap_bpm(detected: f32, duration_s: f32) -> f32` — candidates `bars * 4 * 60 / duration_s` for bars in 1..=32 inside 70–180; return the candidate closest to `detected` (or to `detected` × 2 / ÷ 2) when within 2 %, else `detected`.
  - `pub fn note_from_f0(f0_hz: f32) -> Option<u8>` — nearest pitch class (A4 = 440), `None` outside 20–5000 Hz.
  - `pub const KEY_MIN_MARGIN: f32 = 0.05;` — keys with lower margin are dropped by the caller.
- [ ] **Step 1: Write failing tests:** `snap_to_bars` (`snap_bpm(119.0, 8.0) == 120.0`; `snap_bpm(60.0, 8.0) == 120.0` via doubling; `snap_bpm(133.0, 8.0) == 133.0`); `note_names` (`note_from_f0(55.0) == Some(9)`, `note_from_f0(261.6) == Some(0)`, `note_from_f0(0.0) == None`); `detects_click_loop_tempo` (Task 4 click loop ⇒ bpm within 2 % of 120 after `snap_bpm`); `detects_a_minor_chord_loop` (8 s of A-C-E sines with 4 re-attacks per bar ⇒ key A minor or C major — accept either, assert pitch is 9 or 0).
- [ ] **Step 2:** `cargo test tempo` fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests + clippy pass.
- [ ] **Step 5:** Commit `Detect tempo, key and root note`.

### Task 7: Library updates in place

**Files:**
- Modify: `src/library.rs`, `src/scan.rs` (pass `mtime` through)

**Interfaces:**
- Produces: `Sample` gains `mtime: u64`; `pub fn mtime(&self, id) -> u64`; `pub fn root_of(&self, id) -> u16`; `pub fn set_tags(&mut self, updates: &[(SampleId, Tags)])` — replaces tags and recomputes `group_counts`/`kind_counts` once per call; `pub fn analysis_key(&self, id) -> (u16, &str, u64, u64)` = (root, rel_path, size, mtime).
- [ ] **Step 1: Write failing test** `set_tags_updates_counts_and_queries`: retag `top.wav` as Loop + {Pad}; `kind_count(Loop) == 2`, `group_count(Pads) == 1`, `query(Scope::Group(Pads))` returns it.
- [ ] **Step 2:** fails. **Step 3:** implement. **Step 4:** tests + clippy pass (perf test still reports < 25 MB index).
- [ ] **Step 5:** Commit `Let analysis update tags in place`.

### Task 8: Analysis cache

**Files:**
- Create: `src/analysis/cache.rs`

**Interfaces:**
- Produces:
  - `pub const ANALYSIS_VERSION: u32 = 1;` (bump whenever `extract` changes output).
  - `pub struct Record { pub root: u16, pub rel_path: String, pub size: u64, pub mtime: u64, pub features: [u8; FEATURE_COUNT], pub bpm_x10: u16 /* 0 = none */, pub key: u8 /* 255 = none, else pitch + 12 * (0 major, 1 minor) */, pub note: u8 /* 255 = none */ }`
  - `pub fn quantize(f: &Features) -> [u8; FEATURE_COUNT]` / `pub fn dequantize(q: &[u8; FEATURE_COUNT]) -> Features` — fixed per-field ranges; log scale for Hz and seconds; documented next to the table.
  - `pub fn encode(roots: &[PathBuf], records: &[Record]) -> Vec<u8>` / `pub fn decode(bytes: &[u8]) -> io::Result<(Vec<PathBuf>, Vec<Record>)>`, same style and guards as `scan.rs` (magic `"CDAN"`, format version, `ANALYSIS_VERSION`; wrong version ⇒ `Err`, which means "analyze everything again").
- [ ] **Step 1: Write failing tests:** `cache_round_trip`; `wrong_analysis_version_is_rejected`; `corrupt_is_rejected` (truncate at every length < full ⇒ `Err`, never panic); `quantize_round_trip_is_close` (Task 4 kick features ⇒ dequantized within 3 % of range per field).
- [ ] **Step 2:** fails. **Step 3:** implement. **Step 4:** tests + clippy pass.
- [ ] **Step 5:** Commit `Cache analysis results`.

### Task 9: Background analyzer and UI integration

**Files:**
- Modify: `src/analysis/mod.rs`, `src/app.rs`

**Interfaces:**
- Consumes: Tasks 4–8.
- Produces (analysis/mod.rs):
  - `pub struct WorkItem { pub id: SampleId, pub path: PathBuf, pub root: u16, pub rel_path: String, pub size: u64, pub mtime: u64 }`
  - `pub enum AnalysisEvent { Tagged(Vec<(SampleId, Tags)>), Progress { done: usize, total: usize }, Finished, Failed(String) }`
  - `pub struct Analyzer` with `new(cache_file: PathBuf, wake: impl Fn() + Send + Sync + 'static) -> Self`, `start(&mut self, roots: Vec<PathBuf>, items: Vec<WorkItem>)` (new generation; cancels the old one, like `Indexer`), `poll(&self) -> Option<AnalysisEvent>` (current generation only), `set_paused(&self, bool)`, `prioritize(&self, ids: &[SampleId])`, `clear_cache(&mut self)` (deletes `analysis.bin`), `Drop` cancels.
  - Coordinator thread: load cache; apply cached records (send `Tagged` for them first); queue the rest (prioritized ids jump the queue); workers (`max(1, cores/2)`) run `decode_mono` → `extract` → `tempo_and_key` when `rule_kind` says Loop or `loop_fit > 0.8` → `AudioResult`; failures count as done with no audio. Every ~1 s: refit `Model` when ≥ 5 % more labelled examples since last fit (then re-`combine` everything), otherwise `combine` only new results; send `Tagged` + `Progress`. Save `analysis.bin` every 30 s and at the end (records for offline roots carried over from the loaded cache). Paused ⇒ workers block on a condvar; missing files are skipped silently.
- App:
  - After each `IndexEvent::Ready`, if `settings.analyze`, build `WorkItem`s and `analyzer.start`.
  - `AnalysisEvent::Tagged` ⇒ `library.set_tags`, `visible_dirty = true` (UI batches already ~1 s apart).
  - Top bar: "Analyzing 12,345 / 155,212" + spinner + Pause/Resume small button while running; nothing after `Finished`.
  - On select ⇒ `analyzer.prioritize(&[id])`; on scope/search change ⇒ prioritize the first 500 visible ids.
  - Settings: "Analyze audio" off ⇒ stop analyzer and retag with `tags_for` (names only); "Analyze again" ⇒ `clear_cache` + restart.
- [ ] **Step 1: Write failing tests** (in `analysis/mod.rs`, using temp dirs + WAVs written in-test):
  - `analyzes_and_caches`: three WAVs (kick-like, hat-like, click loop) ⇒ events end in `Finished`; `Tagged` covers all three ids; second `start` with the same items sends `Tagged` for all three without decoding (assert via a test hook counter `decoded_count()` under `cfg(test)`).
  - `restart_drops_stale_generation`: `start` twice quickly ⇒ `poll` never yields events from the first generation.
  - `missing_file_is_skipped`: one path that doesn't exist ⇒ still `Finished`, no `Failed`.
  - `offline_root_records_survive`: cache has records for root 1; start with only root 0 online items ⇒ saved cache still contains root 1 records.
- [ ] **Step 2:** fails. **Step 3:** implement. **Step 4:** tests + clippy pass; run the app on the real library: progress counts up, the window stays responsive, Pause stops disk activity, CPU drops to 0 % after "Finished", second launch finishes in seconds.
- [ ] **Step 5:** Commit `Analyze samples in the background`.

### Task 10: Evaluate, tune, document

**Files:**
- Create: `src/analysis/eval.rs`
- Modify: `src/analysis/classify.rs` (thresholds), `README.md`, `CLAUDE.md`

**Interfaces:**
- Produces: `#[test] #[ignore] fn eval_library()` reading the folder from env `CRATEDIG_EVAL_DIR`; groups files by top-level pack folder; for each pack, fits `Model` on the *other* packs' name-labelled features; reports per-category precision/recall (audio only, vs file-name `near` categories, excluding abstentions), loop-vs-one-shot accuracy (vs name kind), BPM accuracy (vs name BPM, ±2 %, half/double = wrong), and files/second. Prints a confusion table.
- [ ] **Step 1:** Implement the eval test; run `CRATEDIG_EVAL_DIR="/Volumes/External SSD/Samples" cargo test --release eval_library -- --ignored --nocapture`; record the baseline numbers in the commit message.
- [ ] **Step 2:** Tune `rule_scores`/`rule_kind` thresholds, judging rules on packs not used while tuning, until the Global Constraints targets are met (or report which miss and by how much).
- [ ] **Step 3:** Update `README.md` (analysis, multiple tags, dice, Settings, data files) and `CLAUDE.md` (status, code map, `ANALYSIS_VERSION` rule).
- [ ] **Step 4:** `cargo fmt && cargo clippy --all-targets && cargo test` pass.
- [ ] **Step 5:** Commit `Tune analysis rules against the evaluation`.
