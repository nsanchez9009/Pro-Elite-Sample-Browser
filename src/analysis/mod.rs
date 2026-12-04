//! Listening to samples: features, classification, tempo and key, caching,
//! and the background worker that ties them together.

pub mod cache;
pub mod classify;
#[cfg(test)]
mod eval;
pub mod features;
mod keynet;
pub mod tempo;

use std::collections::HashMap;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::library::SampleId;
use crate::library::naming::{NameTags, Tags, name_tags};
use crate::store;
use cache::{Packed, Record};
use classify::{AudioResult, Model, combine};

/// How much of each file is listened to.
const MAX_LISTEN: Duration = Duration::from_secs(30);
/// Highest sample rate tempo and key detection accept. Real audio stays far
/// below; a damaged file's absurd rate would otherwise ask for gigabytes.
const MAX_RATE: u32 = 384_000;
/// How often results go to the UI.
const FLUSH_EVERY: Duration = Duration::from_secs(1);
/// How often progress is saved, so a crash or quit loses little.
const SAVE_EVERY: Duration = Duration::from_secs(30);
/// Refit the model once the clearly named examples grew by this factor.
const REFIT_GROWTH: f32 = 1.05;
/// Fewer clearly named examples than this aren't worth fitting.
const MIN_FIT: usize = 40;
/// A pitched one-shot gets a root note above this clarity.
const NOTE_CLARITY: f32 = 0.5;
/// Prioritized ids kept at most (the newest win).
const MAX_PRIORITY: usize = 4096;

/// One file to listen to. `root` indexes the roots passed to `start`;
/// `rel_path` is `/`-separated.
#[derive(Clone, Debug)]
pub struct WorkItem {
    pub id: SampleId,
    pub root: u16,
    pub rel_path: String,
    pub size: u64,
    pub mtime: u64,
}

#[derive(Debug)]
pub enum AnalysisEvent {
    /// New tags for these samples.
    Tagged(Vec<(SampleId, Tags)>),
    Progress {
        done: usize,
        total: usize,
    },
    Finished,
    Failed(String),
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Pause state, shared by every run.
#[derive(Default)]
struct Control {
    paused: Mutex<bool>,
    resume: Condvar,
}

impl Control {
    /// Blocks while paused, waking now and then to notice `cancel`.
    fn wait_while_paused(&self, cancel: &AtomicBool) {
        let mut paused = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        while *paused && !cancel.load(Ordering::Relaxed) {
            paused = self
                .resume
                .wait_timeout(paused, Duration::from_millis(250))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// State of one run (generation).
#[derive(Default)]
struct Run {
    cancel: AtomicBool,
    /// Set with `cancel` when the cache is being thrown away: don't save.
    discard: AtomicBool,
    priority: Mutex<VecDeque<SampleId>>,
}

/// Listens to samples in the background, one run at a time; starting a new
/// run cancels the old one and its late results are dropped.
pub struct Analyzer {
    cache_file: PathBuf,
    wake: Wake,
    tx: Sender<(u64, AnalysisEvent)>,
    rx: Receiver<(u64, AnalysisEvent)>,
    generation: u64,
    control: Arc<Control>,
    run: Arc<Run>,
    coordinator: Option<JoinHandle<()>>,
    decoded: Arc<AtomicUsize>,
}

impl Analyzer {
    /// `wake` is called after each event is sent, to get the UI to look.
    pub fn new(cache_file: PathBuf, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            cache_file,
            wake: Arc::new(wake),
            tx,
            rx,
            generation: 0,
            control: Arc::default(),
            run: Arc::default(),
            coordinator: None,
            decoded: Arc::default(),
        }
    }

    /// Analyzes `items` (cached results first, then the rest).
    pub fn start(&mut self, roots: Vec<PathBuf>, items: Vec<WorkItem>) {
        let previous = self.coordinator.take();
        self.stop();
        self.run = Arc::default();
        let job = Job {
            generation: self.generation,
            roots: roots.into(),
            items: items.into(),
            cache_file: self.cache_file.clone(),
            tx: self.tx.clone(),
            wake: Arc::clone(&self.wake),
            control: Arc::clone(&self.control),
            run: Arc::clone(&self.run),
            decoded: Arc::clone(&self.decoded),
            previous,
        };
        let spawned = std::thread::Builder::new()
            .name("cratedig-analyze".into())
            .spawn(move || job.run());
        match spawned {
            Ok(handle) => self.coordinator = Some(handle),
            Err(e) => {
                let _ = self.tx.send((
                    self.generation,
                    AnalysisEvent::Failed(format!("couldn't start analysis: {e}")),
                ));
            }
        }
    }

    /// Cancels the current run (it still saves what it has); its events are
    /// dropped from now on.
    pub fn stop(&mut self) {
        self.run.cancel.store(true, Ordering::Relaxed);
        self.control.resume.notify_all();
        self.generation += 1;
        self.coordinator = None;
    }

    /// The next event from the current run, if any.
    pub fn poll(&self) -> Option<AnalysisEvent> {
        loop {
            let (generation, event) = self.rx.try_recv().ok()?;
            if generation == self.generation {
                return Some(event);
            }
        }
    }

    pub fn set_paused(&self, paused: bool) {
        *self.control.paused.lock().unwrap_or_else(PoisonError::into_inner) = paused;
        self.control.resume.notify_all();
    }

    /// Listens to these next, in this order, ahead of anything asked before.
    pub fn prioritize(&self, ids: &[SampleId]) {
        let mut q = self.run.priority.lock().unwrap_or_else(PoisonError::into_inner);
        for &id in ids.iter().rev() {
            q.push_front(id);
        }
        q.truncate(MAX_PRIORITY);
    }

    /// Stops the current run without saving and deletes the cache, so the
    /// next `start` listens to everything again.
    pub fn clear_cache(&mut self) -> std::io::Result<()> {
        self.run.discard.store(true, Ordering::Relaxed);
        let coordinator = self.coordinator.take();
        self.stop();
        if let Some(c) = coordinator {
            let _ = c.join();
        }
        match std::fs::remove_file(&self.cache_file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    #[cfg(test)]
    fn decoded_count(&self) -> usize {
        self.decoded.load(Ordering::Relaxed)
    }
}

impl Drop for Analyzer {
    /// Cancels and waits for the run to save its progress.
    fn drop(&mut self) {
        let coordinator = self.coordinator.take();
        self.stop();
        if let Some(c) = coordinator {
            let _ = c.join();
        }
    }
}

/// Work shared by the workers of one run.
struct Queue {
    roots: Arc<[PathBuf]>,
    items: Arc<[WorkItem]>,
    /// Indexes into `items` still to listen to, in order.
    pending: Vec<usize>,
    cursor: AtomicUsize,
    taken: Vec<AtomicBool>,
    index_of: HashMap<SampleId, usize>,
}

impl Queue {
    fn path(&self, i: usize) -> Option<PathBuf> {
        let it = &self.items[i];
        let mut p = self.roots.get(usize::from(it.root))?.clone();
        p.extend(it.rel_path.split('/'));
        Some(p)
    }

    fn next(&self, run: &Run) -> Option<usize> {
        {
            let mut q = run.priority.lock().unwrap_or_else(PoisonError::into_inner);
            while let Some(id) = q.pop_front() {
                if let Some(&i) = self.index_of.get(&id)
                    && !self.taken[i].swap(true, Ordering::Relaxed)
                {
                    return Some(i);
                }
            }
        }
        loop {
            let &i = self.pending.get(self.cursor.fetch_add(1, Ordering::Relaxed))?;
            if !self.taken[i].swap(true, Ordering::Relaxed) {
                return Some(i);
            }
        }
    }
}

// One malformed file must not take the app down (and again at every launch,
// since it is never cached): decoder panics are caught per file.
const _: () = assert!(cfg!(panic = "unwind"), "analysis needs panic = \"unwind\"");

/// Runs `f`, treating a panic as "couldn't read the file".
fn guarded<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .ok()
        .flatten()
}

/// Shortest file that could be a loop: one bar at 180 BPM is 1.33 s.
const MIN_LOOP_S: f32 = 1.2;

/// Whether to measure tempo and key. Not gated on the rules' loop guess: the
/// name can still make a long file a loop, and `combine` drops the BPM of
/// anything that ends up a one-shot.
fn wants_tempo(f: &features::Features) -> bool {
    f.duration_s >= MIN_LOOP_S || f.loop_fit > 0.8
}

/// Decodes and measures one file; `None` if it can't be read.
fn listen(path: &Path, mono: &mut Vec<f32>, decoded: &AtomicUsize) -> Option<Packed> {
    let rate = crate::audio::decode_mono_into(path, MAX_LISTEN, mono).ok()?;
    let mono = &mono[..];
    decoded.fetch_add(1, Ordering::Relaxed);
    let features = features::extract(mono, rate);
    let (bpm, key) = if wants_tempo(&features) {
        (tempo::tempo(mono, rate), keynet::key(mono, rate))
    } else {
        (None, None)
    };
    let key = key.filter(|&(_, conf)| conf >= keynet::KEY_MIN_CONF);
    Some(Packed::new(&AudioResult {
        features,
        bpm: bpm.map(|b| tempo::snap_bpm(b, features.duration_s)),
        key: key.map(|(k, _)| k),
        key_conf: key.map_or(0, |(_, conf)| (conf.clamp(0.0, 1.0) * 254.0).round() as u8),
        note: (features.pitch_clarity >= NOTE_CLARITY)
            .then(|| tempo::note_from_f0(features.f0_hz))
            .flatten(),
    }))
}

struct Job {
    generation: u64,
    roots: Arc<[PathBuf]>,
    items: Arc<[WorkItem]>,
    cache_file: PathBuf,
    tx: Sender<(u64, AnalysisEvent)>,
    wake: Wake,
    control: Arc<Control>,
    run: Arc<Run>,
    decoded: Arc<AtomicUsize>,
    /// The cancelled run before this one: waited for, off the UI thread, so
    /// its final save lands before this run reads the cache.
    previous: Option<JoinHandle<()>>,
}

/// The coordinator's view of every item.
struct State {
    names: Vec<NameTags>,
    /// What listening found, compact; the same whether fresh or cached, so
    /// tags don't shift between the first run and later ones.
    audio: Vec<Option<Packed>>,
    /// Tags last sent to the UI.
    sent: Vec<Option<Tags>>,
    /// Items with new audio since the last flush.
    fresh: Vec<usize>,
    model: Option<Model>,
    /// Clearly named examples the model was last fitted on.
    fitted_on: usize,
    /// Cached records for roots not in this run (offline drives): kept.
    carried: Vec<(PathBuf, Record)>,
}

impl Job {
    fn send(&self, event: AnalysisEvent) {
        if self.tx.send((self.generation, event)).is_ok() {
            (self.wake)();
        }
    }

    fn cancelled(&self) -> bool {
        self.run.cancel.load(Ordering::Relaxed)
    }

    fn run(mut self) {
        if let Some(previous) = self.previous.take() {
            let _ = previous.join();
        }
        let n = self.items.len();
        let (mut state, pending) = self.load();
        let mut done = n - pending.len();
        let dirty = !pending.is_empty();
        self.flush(&mut state, done);
        if self.cancelled() {
            return;
        }

        let queue = Arc::new(Queue {
            roots: Arc::clone(&self.roots),
            items: Arc::clone(&self.items),
            cursor: AtomicUsize::new(0),
            taken: (0..n).map(|_| AtomicBool::new(true)).collect(),
            index_of: self.items.iter().enumerate().map(|(i, it)| (it.id, i)).collect(),
            pending,
        });
        for &i in &queue.pending {
            queue.taken[i].store(false, Ordering::Relaxed);
        }
        let (rtx, rrx) = mpsc::channel::<(usize, Option<Packed>)>();
        let threads = std::thread::available_parallelism().map_or(2, |c| c.get()) / 2;
        for _ in 0..threads.clamp(1, queue.pending.len().max(1)) {
            let (queue, run, control, decoded, rtx) = (
                Arc::clone(&queue),
                Arc::clone(&self.run),
                Arc::clone(&self.control),
                Arc::clone(&self.decoded),
                rtx.clone(),
            );
            let _ = std::thread::Builder::new()
                .name("cratedig-listen".into())
                .spawn(move || {
                    // Reused for every file: allocating one per file leaves
                    // the allocator holding hundreds of MB it never returns.
                    let mut buf = Vec::new();
                    loop {
                        control.wait_while_paused(&run.cancel);
                        if run.cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let Some(i) = queue.next(&run) else { return };
                        let result = queue
                            .path(i)
                            .and_then(|p| guarded(|| listen(&p, &mut buf, &decoded)));
                        if rtx.send((i, result)).is_err() {
                            return;
                        }
                    }
                });
        }
        drop(rtx);

        let (mut last_flush, mut last_save) = (Instant::now(), Instant::now());
        while done < n {
            if self.cancelled() {
                if !self.run.discard.load(Ordering::Relaxed) && dirty {
                    self.save(&state);
                }
                return;
            }
            match rrx.recv_timeout(Duration::from_millis(100)) {
                Ok((i, result)) => {
                    done += 1;
                    if let Some(a) = result {
                        state.audio[i] = Some(a);
                        state.fresh.push(i);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                // Every worker is gone (none could start, or one panicked).
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if last_flush.elapsed() >= FLUSH_EVERY {
                self.flush(&mut state, done);
                last_flush = Instant::now();
            }
            if last_save.elapsed() >= SAVE_EVERY {
                self.save(&state);
                last_save = Instant::now();
            }
        }
        self.flush(&mut state, done);
        if dirty {
            self.save(&state);
        }
        self.send(AnalysisEvent::Finished);
    }

    /// Reads the cache: results for unchanged files, and the indexes of the
    /// items that still need listening to.
    fn load(&self) -> (State, Vec<usize>) {
        let n = self.items.len();
        let (old_roots, old_records) = std::fs::read(&self.cache_file)
            .ok()
            .and_then(|b| cache::decode(&b).ok())
            .unwrap_or_default();
        let mut audio = vec![None; n];
        let mut pending = Vec::new();
        {
            let root_map: Vec<Option<u16>> = self
                .roots
                .iter()
                .map(|r| {
                    old_roots
                        .iter()
                        .position(|o| o == r)
                        .and_then(|i| u16::try_from(i).ok())
                })
                .collect();
            let by_key: HashMap<(u16, &str), &Record> = old_records
                .iter()
                .map(|r| ((r.root, r.rel_path.as_str()), r))
                .collect();
            for (i, it) in self.items.iter().enumerate() {
                let hit = root_map
                    .get(usize::from(it.root))
                    .copied()
                    .flatten()
                    .and_then(|r| by_key.get(&(r, it.rel_path.as_str())))
                    .filter(|r| r.size == it.size && r.mtime == it.mtime);
                match hit {
                    Some(r) => audio[i] = Some(r.packed()),
                    None => pending.push(i),
                }
            }
        }
        let mut has_items = vec![false; self.roots.len()];
        for it in self.items.iter() {
            if let Some(h) = has_items.get_mut(usize::from(it.root)) {
                *h = true;
            }
        }
        let carried = old_records
            .into_iter()
            .filter_map(|r| {
                let path = old_roots.get(usize::from(r.root))?;
                let in_run = self.roots.iter().zip(&has_items).any(|(p, &h)| h && p == path);
                (!in_run).then(|| (path.clone(), r))
            })
            .collect();
        let state = State {
            names: self.items.iter().map(|it| name_tags(&it.rel_path)).collect(),
            fresh: (0..n).filter(|&i| audio[i].is_some()).collect(),
            audio,
            sent: vec![None; n],
            model: None,
            fitted_on: 0,
            carried,
        };
        (state, pending)
    }

    /// Recombines what changed (everything, after a refit), sends tags that
    /// differ from what the UI has, and progress.
    fn flush(&self, state: &mut State, done: usize) {
        let labelled = || {
            state
                .audio
                .iter()
                .zip(&state.names)
                .filter_map(|(a, n)| Some((a.as_ref()?, n.near)).filter(|(_, c)| !c.is_empty()))
        };
        let count = labelled().count();
        let refit = count >= MIN_FIT
            && count as f32 >= state.fitted_on as f32 * REFIT_GROWTH
            && count > state.fitted_on;
        let todo: Vec<usize> = if refit {
            let examples: Vec<_> = labelled().map(|(p, c)| (p.audio().features, c)).collect();
            state.model = Some(Model::fit(examples.iter().map(|(f, c)| (f, *c))));
            state.fitted_on = count;
            state.fresh.clear();
            (0..state.audio.len())
                .filter(|&i| state.audio[i].is_some())
                .collect()
        } else {
            std::mem::take(&mut state.fresh)
        };
        let mut tagged = Vec::new();
        for i in todo {
            let audio = state.audio[i].map(|p| p.audio());
            let tags = combine(&state.names[i], audio.as_ref(), state.model.as_ref());
            if state.sent[i] != Some(tags) {
                state.sent[i] = Some(tags);
                tagged.push((self.items[i].id, tags));
            }
        }
        if !tagged.is_empty() {
            self.send(AnalysisEvent::Tagged(tagged));
        }
        self.send(AnalysisEvent::Progress {
            done,
            total: self.items.len(),
        });
    }

    fn save(&self, state: &State) {
        let mut roots = self.roots.to_vec();
        let mut records: Vec<Record> = self
            .items
            .iter()
            .zip(&state.audio)
            .filter_map(|(it, a)| {
                Some(Record::from_packed(
                    (it.root, &it.rel_path, it.size, it.mtime),
                    (*a)?,
                ))
            })
            .collect();
        for (path, r) in &state.carried {
            let root = match roots.iter().position(|p| p == path) {
                Some(i) => i,
                None => {
                    roots.push(path.clone());
                    roots.len() - 1
                }
            };
            let Ok(root) = u16::try_from(root) else { continue };
            records.push(Record { root, ..r.clone() });
        }
        if let Err(e) = store::write_atomic(&self.cache_file, &cache::encode(&roots, &records)) {
            self.send(AnalysisEvent::Failed(format!("couldn't save the analysis: {e}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::analysis::classify::rule_kind;
    use crate::analysis::features::{Features, synth};
    use crate::library::naming::Kind;

    #[test]
    fn a_panicking_decode_is_an_unreadable_file() {
        assert_eq!(guarded(|| -> Option<u8> { panic!("decoder bug") }), None);
        assert_eq!(guarded(|| Some(3)), Some(3));
    }

    #[test]
    fn tempo_runs_on_anything_long_enough_to_be_a_loop() {
        // A held note sounds like a one-shot to the rules, but a file this long
        // may still be named a loop; the name decides later.
        let held = Features {
            duration_s: 2.0,
            ..Features::default()
        };
        assert_eq!(rule_kind(&held).0, Kind::OneShot);
        assert!(wants_tempo(&held));
        let kick = features::extract(&synth::kick(), synth::RATE);
        assert!(!wants_tempo(&kick));
    }

    fn write_wav(path: &Path, samples: &[f32]) {
        let data: Vec<u8> = samples
            .iter()
            .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
            .collect();
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes()); // PCM
        b.extend_from_slice(&1u16.to_le_bytes()); // mono
        b.extend_from_slice(&synth::RATE.to_le_bytes());
        b.extend_from_slice(&(synth::RATE * 2).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(&data);
        std::fs::write(path, b).unwrap();
    }

    /// A fresh folder with a.wav (kick), b.wav (hat), c.wav (loop).
    fn fixture(name: &str) -> (PathBuf, Vec<WorkItem>) {
        let dir = std::env::temp_dir().join(format!("cratedig-analysis-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sounds = [
            ("a.wav", synth::kick()),
            ("b.wav", synth::hat()),
            ("c.wav", synth::click_loop(120.0, 2)),
        ];
        let items = sounds
            .iter()
            .enumerate()
            .map(|(i, (file, x))| {
                let path = dir.join(file);
                write_wav(&path, x);
                item(i as SampleId, &dir, file)
            })
            .collect();
        (dir, items)
    }

    fn item(id: SampleId, dir: &Path, file: &str) -> WorkItem {
        let path = dir.join(file);
        let meta = std::fs::metadata(&path).ok();
        WorkItem {
            id,
            root: 0,
            rel_path: file.to_owned(),
            size: meta.as_ref().map_or(0, |m| m.len()),
            mtime: 1,
        }
    }

    /// Events until `Finished`; panics after 30 s.
    fn run(a: &Analyzer) -> Vec<AnalysisEvent> {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut out = Vec::new();
        loop {
            while let Some(e) = a.poll() {
                let done = matches!(e, AnalysisEvent::Finished);
                out.push(e);
                if done {
                    return out;
                }
            }
            assert!(Instant::now() < deadline, "no Finished: {out:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn tagged(events: &[AnalysisEvent]) -> HashSet<SampleId> {
        events
            .iter()
            .filter_map(|e| match e {
                AnalysisEvent::Tagged(v) => Some(v.iter().map(|(id, _)| *id)),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn analyzes_and_caches() {
        let (dir, items) = fixture("caches");
        let mut a = Analyzer::new(dir.join("analysis.bin"), || {});
        a.start(vec![dir.clone()], items.clone());
        let events = run(&a);
        assert_eq!(tagged(&events), HashSet::from([0, 1, 2]));
        assert!(
            !events.iter().any(|e| matches!(e, AnalysisEvent::Failed(_))),
            "{events:?}"
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, AnalysisEvent::Progress { done: 3, total: 3 }))
        );
        assert_eq!(a.decoded_count(), 3);

        a.start(vec![dir.clone()], items);
        assert_eq!(tagged(&run(&a)), HashSet::from([0, 1, 2]));
        assert_eq!(a.decoded_count(), 3, "second run should come from the cache");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restart_drops_stale_generation() {
        let (dir, items) = fixture("restart");
        let mut a = Analyzer::new(dir.join("analysis.bin"), || {});
        let first: Vec<WorkItem> = items
            .iter()
            .cloned()
            .map(|mut i| {
                i.id += 100;
                i
            })
            .collect();
        a.start(vec![dir.clone()], first);
        a.start(vec![dir.clone()], items);
        let ids = tagged(&run(&a));
        assert!(ids.iter().all(|&id| id < 100), "{ids:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restart_reuses_what_the_cancelled_run_saved() {
        let dir = std::env::temp_dir().join(format!("cratedig-analysis-reuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let n = 600;
        let items: Vec<WorkItem> = (0..n)
            .map(|i| {
                let file = format!("{i}.wav");
                write_wav(&dir.join(&file), &synth::hat());
                item(i as SampleId, &dir, &file)
            })
            .collect();
        let mut a = Analyzer::new(dir.join("analysis.bin"), || {});
        a.start(vec![dir.clone()], items.clone());
        let deadline = Instant::now() + Duration::from_secs(30);
        while a.decoded_count() < n / 2 {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        a.start(vec![dir.clone()], items);
        run(&a);
        let workers = std::thread::available_parallelism().map_or(2, |c| c.get());
        let decoded = a.decoded_count();
        assert!(decoded <= n + workers, "decoded {decoded} for {n} files");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_skipped() {
        let (dir, mut items) = fixture("missing");
        items.push(item(3, &dir, "gone.wav"));
        let mut a = Analyzer::new(dir.join("analysis.bin"), || {});
        a.start(vec![dir.clone()], items);
        let events = run(&a);
        assert!(
            !events.iter().any(|e| matches!(e, AnalysisEvent::Failed(_))),
            "{events:?}"
        );
        assert!(!tagged(&events).contains(&3));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn offline_root_records_survive() {
        let (dir, items) = fixture("offline");
        let offline = PathBuf::from("/Volumes/Gone Drive/Samples");
        let kept = cache::Record {
            root: 1,
            rel_path: "Kicks/k.wav".into(),
            size: 9,
            mtime: 9,
            features: [7; features::FEATURE_COUNT],
            bpm_x10: 0,
            key: cache::NONE,
            key_conf: 0,
            note: cache::NONE,
        };
        let file = dir.join("analysis.bin");
        std::fs::write(
            &file,
            cache::encode(&[dir.clone(), offline.clone()], std::slice::from_ref(&kept)),
        )
        .unwrap();
        let mut a = Analyzer::new(file.clone(), || {});
        a.start(vec![dir.clone()], items);
        run(&a);
        let (roots, records) = cache::decode(&std::fs::read(&file).unwrap()).unwrap();
        let back = records
            .iter()
            .find(|r| r.rel_path == kept.rel_path)
            .expect("offline record kept");
        assert_eq!(roots[usize::from(back.root)], offline);
        assert_eq!(records.len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
