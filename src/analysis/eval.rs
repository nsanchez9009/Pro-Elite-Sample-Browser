//! Accuracy of audio-only tagging against what file names say, on a real
//! library. Reads features from the app's analysis cache (run the app on the
//! library first), so tuning rules takes seconds, not a re-decode.
//!
//!   CRATEDIG_EVAL_DIR="/path/to/library" cargo test --release eval_library -- --ignored --nocapture
//!
//! Optional: CRATEDIG_EVAL_CACHE=path/to/analysis.bin (default: the app's).
//! Scored per pack (top-level folder): the learned model for a pack is fitted
//! on the other packs only.

use std::collections::HashMap;
use std::path::PathBuf;

use super::cache::{self, Packed};
use super::classify::{Model, combine, rule_kind, rule_scores};
use crate::library::naming::{Category, CategorySet, Kind, NameTags, name_tags};

/// Categories the targets cover: drums, 808 and bass.
const SCORED: [Category; 9] = [
    Category::Kick,
    Category::Snare,
    Category::Clap,
    Category::HiHat,
    Category::Cymbal,
    Category::Tom,
    Category::Percussion,
    Category::Bass808,
    Category::Bass,
];

struct Sample {
    pack: usize,
    name: NameTags,
    packed: Packed,
    /// File name says drum loop (drum, beat, break, top, perc).
    drum_loop: bool,
}

#[derive(Default)]
struct Tally {
    right: usize,
    total: usize,
    abstained: usize,
}

impl Tally {
    fn add(&mut self, guess: Option<bool>) {
        match guess {
            Some(ok) => {
                self.total += 1;
                self.right += usize::from(ok);
            }
            None => self.abstained += 1,
        }
    }

    fn show(&self, what: &str) {
        let pct = |a: usize, b: usize| if b == 0 { 0.0 } else { 100.0 * a as f64 / b as f64 };
        println!(
            "{what:<28} {:>6.1} % right of {:>7} answered; abstained on {:>6} ({:.1} %)",
            pct(self.right, self.total),
            self.total,
            self.abstained,
            pct(self.abstained, self.total + self.abstained),
        );
    }
}

fn load() -> Vec<Sample> {
    let dir = std::env::var_os("CRATEDIG_EVAL_DIR")
        .map(PathBuf::from)
        .expect("set CRATEDIG_EVAL_DIR");
    let cache_file = std::env::var_os("CRATEDIG_EVAL_CACHE")
        .map(PathBuf::from)
        .or_else(|| crate::store::data_dir().map(|d| d.join("analysis.bin")))
        .expect("no analysis cache");
    let (roots, records) = cache::decode(&std::fs::read(&cache_file).expect("read the analysis cache"))
        .expect("decode the analysis cache");
    let root = roots
        .iter()
        .position(|r| *r == dir)
        .expect("the cache has no results for CRATEDIG_EVAL_DIR");
    let mut packs: HashMap<String, usize> = HashMap::new();
    records
        .iter()
        .filter(|r| usize::from(r.root) == root)
        .map(|r| {
            let top = r.rel_path.split('/').next().unwrap_or_default().to_owned();
            let next = packs.len();
            Sample {
                pack: *packs.entry(top).or_insert(next),
                name: name_tags(&r.rel_path),
                packed: r.packed(),
                drum_loop: {
                    let file = r.rel_path.rsplit('/').next().unwrap_or_default().to_lowercase();
                    ["drum", "beat", "break", "top loop", "perc"]
                        .iter()
                        .any(|w| file.contains(w))
                },
            }
        })
        .collect()
}

#[test]
#[ignore = "needs a real, analyzed library"]
fn eval_library() {
    let samples = load();
    let packs = samples.iter().map(|s| s.pack).max().map_or(0, |m| m + 1);
    println!("{} samples in {packs} packs", samples.len());
    let audio: Vec<_> = samples.iter().map(|s| s.packed.audio()).collect();

    let (mut drums, mut kind, mut bpm) = (Tally::default(), Tally::default(), Tally::default());
    let mut variants: [Tally; 2] = Default::default();
    let mut confident: [Tally; 2] = Default::default();
    let mut bpm_why = [0usize; 4]; // missing, right, half/double, other
    let mut key_why = [0usize; 4]; // missing, right, relative, other
    let mut drum_keys = [0usize; 2]; // drum loops without a named key: [total, given a key]
    let mut per: HashMap<Category, (Tally, usize)> = HashMap::new(); // (recall tally, predicted count)
    let mut confusion: HashMap<(Category, Option<Category>), usize> = HashMap::new();

    for pack in 0..packs {
        let model = Model::fit(
            samples
                .iter()
                .zip(&audio)
                .filter(|(s, _)| s.pack != pack && !s.name.near.is_empty())
                .map(|(s, a)| (&a.features, s.name.near)),
        );
        for (s, a) in samples.iter().zip(&audio).filter(|(s, _)| s.pack == pack) {
            if let [t] = s.name.near.iter().collect::<Vec<_>>()[..]
                && SCORED.contains(&t)
            {
                let argmax = |p: [Option<f32>; 17]| {
                    Category::ALL
                        .into_iter()
                        .filter_map(|c| Some((c, p[c as usize]?)))
                        .max_by(|a, b| a.1.total_cmp(&b.1))
                };
                let rules = rule_scores(&a.features);
                let rule_best = Category::ALL
                    .into_iter()
                    .map(|c| (c, rules[c as usize]))
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .filter(|b| b.1 > 0.0);
                for (i, guess) in [argmax(model.probs(&a.features)), rule_best]
                    .into_iter()
                    .enumerate()
                {
                    variants[i].add(guess.map(|(g, _)| g == t));
                    if let Some((g, p)) = guess
                        && p >= 0.5
                    {
                        confident[i].add(Some(g == t));
                    } else {
                        confident[i].add(None);
                    }
                }
            }
            let heard = combine(&NameTags::default(), Some(a), Some(&model));
            // Categories: samples named as exactly one scored category.
            let truth: Vec<Category> = s.name.near.iter().collect();
            if let [t] = truth[..]
                && SCORED.contains(&t)
            {
                let guess = heard.primary;
                drums.add(guess.map(|g| s.name.near.contains(g) || heard.categories.contains(t)));
                *confusion.entry((t, guess)).or_default() += 1;
                per.entry(t)
                    .or_default()
                    .0
                    .add(guess.map(|_| heard.categories.contains(t)));
            }
            for c in heard.categories.iter() {
                if !s.name.near.is_empty() {
                    per.entry(c).or_default().1 += 1;
                }
            }
            // Kind: samples whose names say loop or one-shot.
            if s.name.kind != Kind::Unknown {
                let (k, conf) = rule_kind(&a.features);
                kind.add((k != Kind::Unknown && conf >= 0.6).then_some(k == s.name.kind));
            }
            // Tempo: loops with a tempo in their name.
            if let Some(want) = s.name.bpm
                && s.name.kind != Kind::OneShot
            {
                let want = f32::from(want);
                bpm.add(Some(a.bpm.is_some_and(|got| (got - want).abs() <= 0.02 * want)));
                match a.bpm {
                    None => bpm_why[0] += 1,
                    Some(got) if (got - want).abs() <= 0.02 * want => bpm_why[1] += 1,
                    Some(got)
                        if (got * 2.0 - want).abs() <= 0.02 * want
                            || (got / 2.0 - want).abs() <= 0.02 * want =>
                    {
                        bpm_why[2] += 1
                    }
                    Some(_) => bpm_why[3] += 1,
                }
            }
            // Key: loops with a key in their name.
            if s.name.kind != Kind::OneShot {
                if let Some(want) = s.name.key {
                    let relative = |k: crate::library::naming::Key| match k.mode {
                        crate::library::naming::Mode::Major => (k.pitch + 9) % 12,
                        crate::library::naming::Mode::Minor => (k.pitch + 3) % 12,
                        crate::library::naming::Mode::Unspecified => 99,
                    };
                    key_why[match a.key {
                        None => 0,
                        Some(k)
                            if k.pitch == want.pitch
                                && (k.mode == want.mode
                                    || want.mode == crate::library::naming::Mode::Unspecified) =>
                        {
                            1
                        }
                        Some(k) if k.mode != want.mode && k.pitch == relative(want) => 2,
                        Some(_) => 3,
                    }] += 1;
                } else if s.drum_loop {
                    drum_keys[0] += 1;
                    drum_keys[1] += usize::from(a.key.is_some());
                }
            }
        }
    }

    println!();
    drums.show("drums + 808/bass (primary)");
    variants[0].show("  model argmax");
    variants[1].show("  rules argmax");
    confident[0].show("  model p>=0.5");
    confident[1].show("  rules >=0.5");
    kind.show("loop vs one-shot");
    bpm.show("bpm within 2 % (missing = wrong)");
    println!(
        "  bpm: missing {} right {} half/double {} other {}",
        bpm_why[0], bpm_why[1], bpm_why[2], bpm_why[3]
    );
    let keyed: usize = key_why[1..].iter().sum();
    println!(
        "key (named): missing {} right {} relative {} other {} -> {:.1} % right of those given a key",
        key_why[0],
        key_why[1],
        key_why[2],
        key_why[3],
        100.0 * key_why[1] as f64 / keyed.max(1) as f64
    );
    println!("drum loops given a key: {} of {}", drum_keys[1], drum_keys[0]);
    println!("\nper category: recall | precision-ish (named samples tagged with it that were named it)");
    for c in SCORED.iter().chain(&[Category::Pad, Category::Fx]) {
        if let Some((t, _)) = per.get(c) {
            let correct_tags = confusion
                .iter()
                .filter(|((t2, g), _)| t2 == c && *g == Some(*c))
                .map(|(_, n)| n)
                .sum::<usize>();
            let predicted = per.get(c).map_or(0, |p| p.1);
            println!(
                "  {:<12} recall {:>5.1} % ({}/{}, {} abstained)   tagged {:>6}, primary-correct {:>6}",
                c.label(),
                100.0 * t.right as f64 / t.total.max(1) as f64,
                t.right,
                t.total,
                t.abstained,
                predicted,
                correct_tags,
            );
        }
    }
    println!("\nconfusion (named → heard primary), top 30:");
    let mut rows: Vec<_> = confusion
        .into_iter()
        .filter(|((t, g), _)| Some(*t) != *g)
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1));
    for ((t, g), n) in rows.into_iter().take(30) {
        println!(
            "  {:<12} → {:<12} {n}",
            t.label(),
            g.map_or("(nothing)", Category::label)
        );
    }
    let _ = CategorySet::empty();
}

/// Analyzes CRATEDIG_EVAL_DIR into CRATEDIG_EVAL_CACHE (required, so the
/// app's own cache is never touched) and prints the rate.
#[test]
#[ignore]
fn eval_analyze() {
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    use super::{AnalysisEvent, Analyzer, WorkItem};

    let dir = PathBuf::from(std::env::var_os("CRATEDIG_EVAL_DIR").expect("set CRATEDIG_EVAL_DIR"));
    let out = PathBuf::from(std::env::var_os("CRATEDIG_EVAL_CACHE").expect("set CRATEDIG_EVAL_CACHE"));
    let scan =
        crate::library::scan::scan(std::slice::from_ref(&dir), &[], &AtomicBool::new(false)).expect("scan");
    let items: Vec<WorkItem> = (0..)
        .zip(scan.entries)
        .map(|(id, e)| WorkItem {
            id,
            root: e.root,
            rel_path: e.rel_path,
            size: e.size,
            mtime: e.mtime,
        })
        .collect();
    let total = items.len();
    let mut analyzer = Analyzer::new(out, || {});
    let started = Instant::now();
    analyzer.start(vec![dir], items);
    loop {
        match analyzer.poll() {
            Some(AnalysisEvent::Finished) => break,
            Some(AnalysisEvent::Failed(e)) => panic!("analysis failed: {e}"),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let secs = started.elapsed().as_secs_f64();
    println!("{total} files in {secs:.0} s: {:.0} files/s", total as f64 / secs);
}

/// Raw audio keys (before KEY_MIN_CONF) of loops whose name gives a key and of
/// drum loops, as TSV in CRATEDIG_KEY_DUMP: for checking KeyNet and picking
/// KEY_MIN_CONF.
#[test]
#[ignore]
fn dump_keys() {
    use std::io::Write;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let dir = PathBuf::from(std::env::var_os("CRATEDIG_EVAL_DIR").expect("set CRATEDIG_EVAL_DIR"));
    let out = PathBuf::from(std::env::var_os("CRATEDIG_KEY_DUMP").expect("set CRATEDIG_KEY_DUMP"));
    let scan =
        crate::library::scan::scan(std::slice::from_ref(&dir), &[], &AtomicBool::new(false)).expect("scan");
    let items: Vec<(String, &str, Option<crate::library::naming::Key>)> = scan
        .entries
        .into_iter()
        .filter_map(|e| {
            let n = name_tags(&e.rel_path);
            let file = e.rel_path.rsplit('/').next().unwrap_or_default().to_lowercase();
            let drum = ["drum", "beat", "break", "top loop", "perc"]
                .iter()
                .any(|w| file.contains(w));
            match (n.key, n.kind) {
                (Some(k), _) => Some((e.rel_path, "named", Some(k))),
                (None, Kind::Loop) if drum => Some((e.rel_path, "drum", None)),
                _ => None,
            }
        })
        .collect();
    println!("{} files", items.len());
    let next = AtomicUsize::new(0);
    let rows = Mutex::new(Vec::new());
    let started = std::time::Instant::now();
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            s.spawn(|| {
                let mut mono = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((rel, what, named)) = items.get(i) else {
                        break;
                    };
                    let path = dir.join(rel);
                    let Ok(rate) = crate::audio::decode_mono_into(&path, super::MAX_LISTEN, &mut mono) else {
                        continue;
                    };
                    let secs = mono.len() as f32 / rate as f32;
                    let (p, m, conf) = super::keynet::key(&mono, rate)
                        .map_or((-1, "none".into(), 0.0), |(k, c)| {
                            (i32::from(k.pitch), format!("{:?}", k.mode), c)
                        });
                    let (np, nm) = named.map_or((-1, "none".into()), |k| {
                        (i32::from(k.pitch), format!("{:?}", k.mode))
                    });
                    rows.lock().unwrap().push(format!(
                        "{}\t{what}\t{np}\t{nm}\t{p}\t{m}\t{conf:.4}\t{secs:.2}",
                        path.display()
                    ));
                    if i.is_multiple_of(1000) {
                        println!("{i}/{}", items.len());
                    }
                }
            });
        }
    });
    let rows = rows.into_inner().unwrap();
    let secs = started.elapsed().as_secs_f64();
    println!(
        "{} files in {secs:.0} s: {:.0} files/s",
        rows.len(),
        rows.len() as f64 / secs
    );
    let mut f = std::fs::File::create(out).expect("create dump");
    writeln!(
        f,
        "path\twhat\tname_pitch\tname_mode\tnet_pitch\tnet_mode\tnet_conf\tsecs"
    )
    .unwrap();
    for r in rows {
        writeln!(f, "{r}").unwrap();
    }
}
