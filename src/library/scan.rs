//! Finding audio files on disk, caching what was found, and doing both on a
//! background thread so the window never waits on the drive.
//!
//! On start the cached index is shown right away; the drive is then walked
//! again and the view is replaced only if something changed. Roots that are
//! not reachable (an unplugged SSD) keep their cached files.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::UNIX_EPOCH;

use crate::library::{Entry, Library};
use crate::store;
use crate::store::binary::{Reader, invalid, put_str, put_u32};

pub const AUDIO_EXTENSIONS: &[&str] = &["wav", "wave", "aif", "aiff", "flac", "mp3", "ogg"];

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

/// Hidden files and folders, including the `._name` files macOS leaves on
/// exFAT drives next to every real file.
fn is_hidden(name: &std::ffi::OsStr) -> bool {
    name.as_encoded_bytes().first() == Some(&b'.')
}

#[derive(Debug, Default)]
pub struct ScanResult {
    pub entries: Vec<Entry>,
    pub online: Vec<bool>,
    /// Files or folders that could not be read (permissions, odd names).
    pub skipped: usize,
}

/// Walks every root. Entries of unreachable roots are taken from `cached`.
/// Returns `None` if `cancel` was set.
pub fn scan(roots: &[PathBuf], cached: &[Entry], cancel: &AtomicBool) -> Option<ScanResult> {
    let mut out = ScanResult::default();
    for (i, root) in roots.iter().enumerate() {
        let root_id = u16::try_from(i).expect("fewer than 65536 places");
        if !root.is_dir() {
            out.online.push(false);
            out.entries
                .extend(cached.iter().filter(|e| e.root == root_id).cloned());
            continue;
        }
        out.online.push(true);
        let walk = walkdir::WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !is_hidden(e.file_name()));
        for item in walk {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let Ok(item) = item else {
                out.skipped += 1;
                continue;
            };
            if !item.file_type().is_file() || !is_audio(item.path()) {
                continue;
            }
            match make_entry(root_id, root, &item) {
                Some(e) => out.entries.push(e),
                None => out.skipped += 1,
            }
        }
    }
    Some(out)
}

fn make_entry(root_id: u16, root: &Path, item: &walkdir::DirEntry) -> Option<Entry> {
    let rel = item.path().strip_prefix(root).ok()?;
    let parts: Vec<&str> = rel.iter().map(|c| c.to_str()).collect::<Option<_>>()?;
    let meta = item.metadata().ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Some(Entry {
        root: root_id,
        rel_path: parts.join("/"),
        size: meta.len(),
        mtime,
    })
}

/// Order-independent summary of a set of entries, to tell whether a rescan
/// found anything new.
fn fingerprint(entries: &[Entry], online: &[bool]) -> u64 {
    let mut sum = 0_u64;
    for e in entries {
        let mut h = DefaultHasher::new();
        e.hash(&mut h);
        sum = sum.wrapping_add(h.finish());
    }
    let mut h = DefaultHasher::new();
    (sum, entries.len(), online).hash(&mut h);
    h.finish()
}

// ---------------------------------------------------------------------------
// Cache file: a small little-endian binary format.
//
//   "CDIX" u32:version
//   u32:roots  { str:path u8:online }*
//   u32:entries { u16:root u64:size u64:mtime str:rel_path }*
//   str = u32:len + UTF-8 bytes

const MAGIC: &[u8; 4] = b"CDIX";
const VERSION: u32 = 1;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cache {
    pub roots: Vec<PathBuf>,
    pub online: Vec<bool>,
    pub entries: Vec<Entry>,
}

pub fn encode_cache<'a>(
    roots: &[PathBuf],
    online: &[bool],
    entries: impl ExactSizeIterator<Item = &'a Entry>,
) -> Vec<u8> {
    let mut b = Vec::with_capacity(64 + entries.len() * 96);
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&VERSION.to_le_bytes());
    put_u32(&mut b, roots.len());
    for (root, &on) in roots.iter().zip(online) {
        put_str(&mut b, &root.to_string_lossy());
        b.push(u8::from(on));
    }
    put_u32(&mut b, entries.len());
    for e in entries {
        b.extend_from_slice(&e.root.to_le_bytes());
        b.extend_from_slice(&e.size.to_le_bytes());
        b.extend_from_slice(&e.mtime.to_le_bytes());
        put_str(&mut b, &e.rel_path);
    }
    b
}

pub fn decode_cache(bytes: &[u8]) -> io::Result<Cache> {
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC || r.u32()? != VERSION {
        return Err(invalid("not a cratedig index, or an older version"));
    }
    let mut cache = Cache::default();
    for _ in 0..r.count(5)? {
        cache.roots.push(PathBuf::from(r.str()?));
        cache.online.push(r.take(1)?[0] != 0);
    }
    let n = r.count(2 + 8 + 8 + 4)?;
    cache.entries.reserve_exact(n);
    for _ in 0..n {
        let root = u16::from_le_bytes(r.array()?);
        if usize::from(root) >= cache.roots.len() {
            return Err(invalid("unknown root"));
        }
        let size = u64::from_le_bytes(r.array()?);
        let mtime = u64::from_le_bytes(r.array()?);
        let rel_path = r.str()?.to_owned();
        cache.entries.push(Entry {
            root,
            rel_path,
            size,
            mtime,
        });
    }
    if !r.0.is_empty() {
        return Err(invalid("trailing bytes"));
    }
    Ok(cache)
}

fn load_cache(file: &Path) -> io::Result<Cache> {
    let mut bytes = Vec::new();
    std::fs::File::open(file)?.read_to_end(&mut bytes)?;
    decode_cache(&bytes)
}

// ---------------------------------------------------------------------------
// Background indexing

pub enum IndexEvent {
    /// A library to show: first from the cache, then again after a rescan
    /// that found changes.
    Ready(Box<Library>),
    /// The rescan is done.
    Scanned {
        skipped: usize,
    },
    Failed(String),
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Runs one indexing job at a time; starting a new one cancels the old one
/// and its late results are dropped.
pub struct Indexer {
    cache_file: PathBuf,
    wake: Wake,
    tx: Sender<(u64, IndexEvent)>,
    rx: Receiver<(u64, IndexEvent)>,
    generation: u64,
    cancel: Arc<AtomicBool>,
}

impl Indexer {
    /// `wake` is called after each event is sent, to get the UI to look.
    pub fn new(cache_file: PathBuf, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            cache_file,
            wake: Arc::new(wake),
            tx,
            rx,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn start(&mut self, roots: Vec<PathBuf>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.generation += 1;

        let job = Job {
            generation: self.generation,
            roots,
            cache_file: self.cache_file.clone(),
            tx: self.tx.clone(),
            wake: Arc::clone(&self.wake),
            cancel: Arc::clone(&self.cancel),
        };
        let spawned = std::thread::Builder::new()
            .name("cratedig-index".into())
            .spawn(move || job.run());
        if let Err(e) = spawned {
            // Report through the normal channel so the UI shows it.
            let _ = self.tx.send((
                self.generation,
                IndexEvent::Failed(format!("couldn't start indexing: {e}")),
            ));
        }
    }

    /// The next event from the current job, if any.
    pub fn poll(&self) -> Option<IndexEvent> {
        loop {
            let (generation, event) = self.rx.try_recv().ok()?;
            if generation == self.generation {
                return Some(event);
            }
        }
    }
}

impl Drop for Indexer {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Job {
    generation: u64,
    roots: Vec<PathBuf>,
    cache_file: PathBuf,
    tx: Sender<(u64, IndexEvent)>,
    wake: Wake,
    cancel: Arc<AtomicBool>,
}

impl Job {
    fn send(&self, event: IndexEvent) {
        if self.tx.send((self.generation, event)).is_ok() {
            (self.wake)();
        }
    }

    fn run(self) {
        let cached = load_cache(&self.cache_file)
            .ok()
            .filter(|c| c.roots == self.roots)
            .unwrap_or_default();
        let cached_print = (!cached.roots.is_empty()).then(|| fingerprint(&cached.entries, &cached.online));
        if cached_print.is_some() {
            self.send(IndexEvent::Ready(Box::new(Library::build(
                self.roots.clone(),
                cached.online.clone(),
                cached.entries.clone(),
            ))));
        }

        let Some(found) = scan(&self.roots, &cached.entries, &self.cancel) else {
            return;
        };
        drop(cached);

        let changed = cached_print != Some(fingerprint(&found.entries, &found.online));
        if changed {
            let bytes = encode_cache(&self.roots, &found.online, found.entries.iter());
            if let Err(e) = store::write_atomic(&self.cache_file, &bytes) {
                self.send(IndexEvent::Failed(format!("couldn't save the index: {e}")));
            }
            self.send(IndexEvent::Ready(Box::new(Library::build(
                self.roots.clone(),
                found.online,
                found.entries,
            ))));
        }
        self.send(IndexEvent::Scanned {
            skipped: found.skipped,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cratedig-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cache_round_trip() {
        let roots = vec![
            PathBuf::from("/a"),
            PathBuf::from("/Volumes/External SSD/Samples"),
        ];
        let online = vec![true, false];
        let entries = vec![
            Entry {
                root: 0,
                rel_path: "Kicks/kick é.wav".into(),
                size: 1234,
                mtime: 99,
            },
            Entry {
                root: 1,
                rel_path: "x.wav".into(),
                size: 0,
                mtime: 0,
            },
        ];
        let bytes = encode_cache(&roots, &online, entries.iter());
        assert_eq!(
            decode_cache(&bytes).unwrap(),
            Cache {
                roots,
                online,
                entries
            }
        );
    }

    #[test]
    fn damaged_cache_never_panics() {
        let entries = [
            Entry {
                root: 0,
                rel_path: "Kicks/a.wav".into(),
                size: 1,
                mtime: 1,
            },
            Entry {
                root: 1,
                rel_path: "b.wav".into(),
                size: 2,
                mtime: 2,
            },
        ];
        let bytes = encode_cache(
            &[PathBuf::from("/a"), PathBuf::from("/b")],
            &[true, false],
            entries.iter(),
        );
        for i in 0..bytes.len() {
            for x in [0x01, 0x80, 0xFF] {
                let mut bad = bytes.clone();
                bad[i] ^= x;
                if let Ok(cache) = decode_cache(&bad) {
                    assert_eq!(cache.roots.len(), cache.online.len());
                    assert!(
                        cache
                            .entries
                            .iter()
                            .all(|e| usize::from(e.root) < cache.roots.len()),
                        "byte {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn corrupt_cache_is_rejected() {
        let bytes = encode_cache(
            &[PathBuf::from("/a")],
            &[true],
            [Entry {
                root: 0,
                rel_path: "a.wav".into(),
                size: 1,
                mtime: 1,
            }]
            .iter(),
        );
        for cut in 0..bytes.len() {
            assert!(decode_cache(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert!(decode_cache(&bad).is_err());
        // A huge entry count must not allocate.
        let mut huge = bytes;
        let at = 4 + 4 + 4 + 4 + 2 + 1;
        huge[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_cache(&huge).is_err());
    }

    #[test]
    fn scans_audio_and_skips_hidden() {
        let dir = temp_dir("scan");
        std::fs::create_dir_all(dir.join("Pack/Kicks")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join("Pack/Kicks/Kick.WAV"), b"1234").unwrap();
        std::fs::write(dir.join("Pack/Kicks/._Kick.WAV"), b"junk").unwrap();
        std::fs::write(dir.join("Pack/readme.txt"), b"").unwrap();
        std::fs::write(dir.join(".hidden/x.wav"), b"").unwrap();

        let missing = dir.join("unplugged");
        let cached = vec![Entry {
            root: 1,
            rel_path: "old.wav".into(),
            size: 5,
            mtime: 5,
        }];
        let r = scan(&[dir.clone(), missing], &cached, &AtomicBool::new(false)).unwrap();
        let paths: Vec<&str> = r.entries.iter().map(|e| e.rel_path.as_str()).collect();
        assert_eq!(paths, ["Pack/Kicks/Kick.WAV", "old.wav"]);
        assert_eq!(r.online, [true, false]);
        assert_eq!(r.entries[0].size, 4);

        assert!(scan(std::slice::from_ref(&dir), &[], &AtomicBool::new(true)).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn indexer_uses_cache_then_rescans() {
        let dir = temp_dir("indexer");
        let lib_dir = dir.join("lib");
        std::fs::create_dir_all(&lib_dir).unwrap();
        std::fs::write(lib_dir.join("a.wav"), b"").unwrap();
        let cache = dir.join("index.bin");

        let wait = |ix: &Indexer| loop {
            if let Some(e) = ix.poll() {
                break e;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };

        let mut ix = Indexer::new(cache.clone(), || {});
        ix.start(vec![lib_dir.clone()]);
        // No cache yet: the scan result comes first.
        assert!(matches!(wait(&ix), IndexEvent::Ready(l) if l.len() == 1));
        assert!(matches!(wait(&ix), IndexEvent::Scanned { .. }));

        // Second run: the cached library, then a rescan that finds nothing
        // new and so sends no second library.
        let mut ix = Indexer::new(cache.clone(), || {});
        ix.start(vec![lib_dir.clone()]);
        assert!(matches!(wait(&ix), IndexEvent::Ready(l) if l.len() == 1));
        assert!(matches!(wait(&ix), IndexEvent::Scanned { .. }));

        // A new file: cached library, then the updated one.
        std::fs::write(lib_dir.join("b.wav"), b"").unwrap();
        let mut ix = Indexer::new(cache, || {});
        ix.start(vec![lib_dir]);
        assert!(matches!(wait(&ix), IndexEvent::Ready(l) if l.len() == 1));
        assert!(matches!(wait(&ix), IndexEvent::Ready(l) if l.len() == 2));
        assert!(matches!(wait(&ix), IndexEvent::Scanned { .. }));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
