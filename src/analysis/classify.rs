//! Turning measurements into tags: hand-written rules for sounds with a clear
//! acoustic signature, a model learned from the user's own clearly named
//! samples, and the merge with what the names say.

use crate::analysis::features::{FEATURE_COUNT, Features};
use crate::library::naming::{Category, CategorySet, Key, Kind, Mode, NAME_SURE, NameTags, Tags, names_only};

/// What listening to one sample found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioResult {
    pub features: Features,
    pub bpm: Option<f32>,
    pub key: Option<Key>,
    /// How sure `key` is, 0..=254.
    pub key_conf: u8,
    /// Pitch class (0..12, C = 0) of a clearly pitched one-shot.
    pub note: Option<u8>,
}

/// Lowest combined score for the audio's best category to become a tag.
const ADD_BEST: f32 = 0.6;
/// Lowest score for the runner-up, which must also be within 80 % of the best.
const ADD_RUNNER_UP: f32 = 0.5;
const RUNNER_UP_RATIO: f32 = 0.8;
/// Lowest kind confidence that overrides the name defaults.
const KIND_CONFIDENCE: f32 = 0.6;
/// Lowest pitch clarity for a one-shot to get a note.
const TONAL_CLARITY: f32 = 0.7;
const RULE_WEIGHT: f32 = 0.4;

/// Categories the rules never judge (no clear acoustic signature).
const RULES_ABSTAIN: [Category; 6] = [
    Category::Synth,
    Category::Keys,
    Category::Guitar,
    Category::Strings,
    Category::Brass,
    Category::Vocal,
];

// ---------------------------------------------------------------------------
// Rules

/// 0 at `lo`, 1 at `hi`, linear between (either order).
fn ramp(x: f32, lo: f32, hi: f32) -> f32 {
    ((x - lo) / (hi - lo)).clamp(0.0, 1.0)
}

fn is_silent(f: &Features) -> bool {
    f.duration_s < 0.02 || f.peak_db <= -90.0
}

/// How much `f` looks like a loop and like a single hit, each 0..1.
fn kind_scores(f: &Features) -> (f32, f32) {
    if is_silent(f) {
        return (0.0, 0.0);
    }
    let looped = ramp(f.loop_fit, 0.75, 0.95)
        * ramp(f.onset_count, 3.0, 6.0)
        * ramp(f.duration_s, 1.0, 1.6)
        * (0.6 + 0.4 * f.onset_regularity);
    let single = ramp(f.onset_count, 4.0, 2.0) * ramp(f.duration_s, 12.0, 5.0);
    (looped, single)
}

/// Loop or one-shot, with a confidence 0..1; `Unknown` when unsure.
pub fn rule_kind(f: &Features) -> (Kind, f32) {
    let (looped, single) = kind_scores(f);
    let (kind, conf) = if looped >= single {
        (Kind::Loop, looped)
    } else {
        (Kind::OneShot, single)
    };
    if conf < 0.5 {
        (Kind::Unknown, conf)
    } else {
        (kind, conf)
    }
}

/// How much `f` sounds like each category, 0..1, indexed by `Category as
/// usize`. Covers sounds with a clear signature only, and only single hits;
/// 0 means "can't tell".
pub fn rule_scores(f: &Features) -> [f32; 17] {
    let mut s = [0.0; 17];
    if is_silent(f) {
        return s;
    }
    let (looped, _) = kind_scores(f);
    let single = 1.0 - looped;
    let b = f.band;
    let low = ramp(b[0] + b[1], 0.45, 0.7);
    let pitched = ramp(f.pitch_clarity, 0.5, 0.8);
    let noisy = ramp(f.flatness, 0.08, 0.25);
    let fast = ramp(f.attack_s, 0.03, 0.01);

    let kick = low * ramp(f.decay_s, 0.9, 0.5) * fast * (0.6 + 0.4 * ramp(f.pitch_drop_st, 1.0, 5.0));
    let b808 =
        low * pitched * ramp(f.f0_hz, 25.0, 30.0) * ramp(f.f0_hz, 130.0, 100.0) * ramp(f.decay_s, 0.4, 0.8);
    let bass = ramp(b[0] + b[1] + b[2], 0.5, 0.8)
        * pitched
        * ramp(f.f0_hz, 30.0, 40.0)
        * ramp(f.f0_hz, 400.0, 300.0)
        * ramp(f.decay_s, 0.2, 0.4)
        * (0.55 + 0.35 * ramp(f.f0_hz, 60.0, 110.0));
    let tom = pitched
        * ramp(f.f0_hz, 60.0, 80.0)
        * ramp(f.f0_hz, 450.0, 350.0)
        * ramp(f.decay_s, 1.2, 0.8)
        * ramp(f.pitch_drop_st, 6.0, 3.0)
        * ramp(b[0], 0.5, 0.3)
        * fast
        * 0.85;
    let mid = ramp(b[2] + b[3], 0.25, 0.5);
    let snare_like = mid * noisy * ramp(f.decay_s, 0.9, 0.5) * ramp(b[4], 0.8, 0.55) * fast;
    let snare = snare_like * (0.75 + 0.25 * ramp(b[1], 0.03, 0.15));
    let clap = snare_like * ramp(b[0] + b[1], 0.3, 0.1) * 0.9;
    let high = ramp(b[4], 0.35, 0.6) * noisy;
    let hat = high * ramp(f.decay_s, 1.0, 0.5);
    let cymbal = high * ramp(f.decay_s, 0.6, 1.2);
    let named_drum = kick.max(snare).max(clap).max(hat).max(cymbal).max(tom);
    let perc = ramp(f.decay_s, 0.8, 0.4) * ramp(b[0], 0.6, 0.3) * fast * 0.65 * (1.0 - named_drum);
    let long = ramp(f.duration_s, 1.5, 4.0);
    let pad = long
        * ramp(f.attack_s, 0.03, 0.25)
        * ramp(f.level_evenness, 0.5, 0.8)
        * ramp(f.pitch_clarity, 0.3, 0.6);
    let fx = long * ramp(f.pitch_clarity, 0.8, 0.5) * 0.7;

    for (c, v) in [
        (Category::Kick, kick),
        (Category::Snare, snare),
        (Category::Clap, clap),
        (Category::HiHat, hat),
        (Category::Cymbal, cymbal),
        (Category::Tom, tom),
        (Category::Percussion, perc),
        (Category::Bass808, b808),
        (Category::Bass, bass),
        (Category::Pad, pad),
        (Category::Fx, fx),
    ] {
        s[c as usize] = (v * single).clamp(0.0, 1.0);
    }
    s
}

// ---------------------------------------------------------------------------
// Learned model: softmax regression on the user's own clearly named samples,
// over standardized features and their squares.

/// A category needs this many examples to be modelled.
const MIN_EXAMPLES: usize = 40;
/// Features that span orders of magnitude; modelled on a log scale.
const LOG_SCALED: [usize; 8] = [0, 1, 2, 11, 12, 16, 19, 20];
/// Passes over the examples per fit.
const EPOCHS: usize = 20;
/// Small libraries still get this many gradient steps.
const MIN_STEPS: usize = 300;

type Vector = [f32; FEATURE_COUNT];

fn transformed(f: &Features) -> Vector {
    let mut a = f.to_array();
    for i in LOG_SCALED {
        a[i] = a[i].max(0.0).ln_1p();
    }
    a
}

#[derive(Clone, Debug)]
pub struct Model {
    mean: Vector,
    scale: Vector,
    classes: Vec<Category>,
    /// Per class: weights for [x, x², 1].
    weights: Vec<Vec<f32>>,
}

const LIN_DIM: usize = 2 * FEATURE_COUNT + 1;
/// Examples per gradient step.
const BATCH: usize = 256;

impl Model {
    fn inputs(&self, f: &Features) -> [f32; LIN_DIM] {
        let x = transformed(f);
        let mut v = [0.0; LIN_DIM];
        for i in 0..FEATURE_COUNT {
            let z = ((x[i] - self.mean[i]) / self.scale[i]).clamp(-6.0, 6.0);
            v[i] = z;
            v[FEATURE_COUNT + i] = z * z / 4.0;
        }
        v[LIN_DIM - 1] = 1.0;
        v
    }

    pub fn fit<'a>(examples: impl IntoIterator<Item = (&'a Features, CategorySet)>) -> Self {
        let data: Vec<(&Features, CategorySet)> = examples.into_iter().collect();
        let n = data.len().max(1) as f32;
        let mut m = Self {
            mean: [0.0; FEATURE_COUNT],
            scale: [0.0; FEATURE_COUNT],
            classes: Vec::new(),
            weights: Vec::new(),
        };
        let xs: Vec<Vector> = data.iter().map(|(f, _)| transformed(f)).collect();
        for x in &xs {
            for i in 0..FEATURE_COUNT {
                m.mean[i] += x[i] / n;
            }
        }
        for x in &xs {
            for i in 0..FEATURE_COUNT {
                m.scale[i] += (x[i] - m.mean[i]).powi(2) / n;
            }
        }
        for v in &mut m.scale {
            *v = if *v > 1e-12 { v.sqrt() } else { 1.0 };
        }
        m.classes = Category::ALL
            .into_iter()
            .filter(|&c| data.iter().filter(|(_, cs)| cs.contains(c)).count() >= MIN_EXAMPLES)
            .collect();
        let k = m.classes.len();
        if k < 2 {
            m.classes.clear();
            return m;
        }
        // Rarer classes weigh more (inverse square root of frequency).
        let freq: Vec<f32> = m
            .classes
            .iter()
            .map(|&c| data.iter().filter(|(_, cs)| cs.contains(c)).count() as f32)
            .collect();
        let rows: Vec<([f32; LIN_DIM], Vec<f32>, f32)> = data
            .iter()
            .filter_map(|(f, cs)| {
                let hits: Vec<usize> = (0..k).filter(|&j| cs.contains(m.classes[j])).collect();
                if hits.is_empty() {
                    return None;
                }
                let mut target = vec![0.0; k];
                let mut w = 0.0;
                for &j in &hits {
                    target[j] = 1.0 / hits.len() as f32;
                    w += 1.0 / freq[j].sqrt();
                }
                Some((m.inputs(f), target, w / hits.len() as f32))
            })
            .collect();
        m.weights = vec![vec![0.0; LIN_DIM]; k];
        // Mini-batch Adam over a deterministic shuffle.
        let (lr, b1, b2) = (0.01_f32, 0.9_f32, 0.999_f32);
        let mut mom = vec![vec![0.0_f32; LIN_DIM]; k];
        let mut vel = vec![vec![0.0_f32; LIN_DIM]; k];
        let mut grad = vec![vec![0.0_f32; LIN_DIM]; k];
        let mut logits = vec![0.0_f32; k];
        let mut order: Vec<usize> = (0..rows.len()).collect();
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut t = 0;
        let epochs = EPOCHS.max(MIN_STEPS.div_ceil(rows.len().div_ceil(BATCH).max(1)));
        for _ in 0..epochs {
            for i in (1..order.len()).rev() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                order.swap(i, (seed % (i as u64 + 1)) as usize);
            }
            for batch in order.chunks(BATCH) {
                grad.iter_mut().for_each(|g| g.fill(0.0));
                let wsum: f32 = batch.iter().map(|&r| rows[r].2).sum();
                for &r in batch {
                    let (x, target, w) = &rows[r];
                    for (j, l) in logits.iter_mut().enumerate() {
                        *l = m.weights[j].iter().zip(x).map(|(a, b)| a * b).sum();
                    }
                    let top = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                    let sum: f32 = logits.iter().map(|l| (l - top).exp()).sum();
                    for j in 0..k {
                        let p = (logits[j] - top).exp() / sum;
                        let g = (p - target[j]) * w / wsum;
                        for (gi, xi) in grad[j].iter_mut().zip(x) {
                            *gi += g * xi;
                        }
                    }
                }
                t += 1;
                let (c1, c2) = (1.0 - b1.powi(t), 1.0 - b2.powi(t));
                for j in 0..k {
                    for i in 0..LIN_DIM {
                        let g = grad[j][i] + 1e-4 * m.weights[j][i];
                        mom[j][i] = b1 * mom[j][i] + (1.0 - b1) * g;
                        vel[j][i] = b2 * vel[j][i] + (1.0 - b2) * g * g;
                        m.weights[j][i] -= lr * (mom[j][i] / c1) / ((vel[j][i] / c2).sqrt() + 1e-8);
                    }
                }
            }
        }
        m
    }

    /// Probability per modelled category (summing to 1 over those);
    /// `None` for categories with too few examples.
    pub fn probs(&self, f: &Features) -> [Option<f32>; 17] {
        let mut out = [None; 17];
        if self.classes.is_empty() {
            return out;
        }
        let x = self.inputs(f);
        let logits: Vec<f32> = self
            .weights
            .iter()
            .map(|w| w.iter().zip(&x).map(|(a, b)| a * b).sum())
            .collect();
        let top = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let sum: f32 = logits.iter().map(|l| (l - top).exp()).sum();
        for (c, l) in self.classes.iter().zip(&logits) {
            out[*c as usize] = Some((l - top).exp() / sum);
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Combining with names

/// Categories that plausibly describe one sound together (a clap-snare
/// layer, an 808 used as a kick).
const FAMILIES: [&[Category]; 7] = {
    use Category::*;
    [
        &[Snare, Clap, Percussion, Tom],
        &[Kick, Bass808],
        &[Bass808, Bass],
        &[HiHat, Cymbal, Percussion],
        &[Synth, Keys, Pad],
        &[Fx, Synth, Pad],
        &[Vocal, Fx],
    ]
};

fn compatible(a: Category, b: Category) -> bool {
    a == b || FAMILIES.iter().any(|f| f.contains(&a) && f.contains(&b))
}

/// Per-category audio score: rules blended with the model where it has a say.
fn audio_scores(f: &Features, model: Option<&Model>) -> [f32; 17] {
    let rules = rule_scores(f);
    if is_silent(f) {
        // The model always picks something; silence has nothing to say.
        return rules;
    }
    let Some(probs) = model.map(|m| m.probs(f)) else {
        return rules;
    };
    let mut s = rules;
    for c in Category::ALL {
        let i = c as usize;
        if let Some(p) = probs[i] {
            s[i] = if RULES_ABSTAIN.contains(&c) {
                p
            } else {
                RULE_WEIGHT * rules[i] + (1.0 - RULE_WEIGHT) * p
            };
        }
    }
    s
}

/// Final tags from name evidence plus, when the sample has been listened to,
/// the audio. Names win where they speak; audio fills gaps and adds tags
/// that fit alongside the named ones.
pub fn combine(name: &NameTags, audio: Option<&AudioResult>, model: Option<&Model>) -> Tags {
    match audio {
        None => names_only(name),
        Some(a) => merge(name, a, &audio_scores(&a.features, model), rule_kind(&a.features)),
    }
}

fn merge(name: &NameTags, audio: &AudioResult, scores: &[f32; 17], (rkind, rconf): (Kind, f32)) -> Tags {
    let mut ranked: Vec<(Category, f32)> = Category::ALL
        .iter()
        .map(|&c| (c, scores[c as usize]))
        .filter(|&(_, s)| s > 0.0)
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut heard: Vec<Category> = Vec::new();
    if let Some(&(best, bs)) = ranked.first()
        && bs >= ADD_BEST
    {
        heard.push(best);
        if let Some(&(next, ns)) = ranked.get(1)
            && ns >= ADD_RUNNER_UP
            && ns >= RUNNER_UP_RATIO * bs
            && compatible(best, next)
        {
            heard.push(next);
        }
    }
    heard.retain(|&c| name.near.iter().all(|n| compatible(n, c)));

    let mut categories = name.near;
    for &c in &heard {
        categories.insert(c);
    }
    if categories.is_empty()
        && let Some(b) = name.best
    {
        categories.insert(b);
    }
    let primary = match name.best {
        Some(b) if name.near.contains(b) => Some(b),
        _ => heard
            .first()
            .copied()
            .or(name.best.filter(|&b| categories.contains(b)))
            .or(categories.iter().next()),
    };

    let kind = match name.kind {
        Kind::Unknown if rkind != Kind::Unknown && rconf >= KIND_CONFIDENCE => rkind,
        Kind::Unknown if name.bpm.is_some() => Kind::Loop,
        Kind::Unknown if primary.is_some_and(Category::is_drum_hit) => Kind::OneShot,
        k => k,
    };
    let bpm = name.bpm.or_else(|| {
        audio
            .bpm
            .filter(|_| kind == Kind::Loop)
            .map(f32::round)
            .filter(|b| (1.0..1000.0).contains(b))
            .map(|b| b as u16)
    });
    let tonal = !primary.is_some_and(Category::is_drum_hit);
    let clarity = audio.features.pitch_clarity;
    let (key, key_conf) = match (name.key, kind) {
        (Some(k), _) => (Some(k), NAME_SURE),
        (None, Kind::Loop) if tonal => (audio.key, audio.key_conf),
        (None, Kind::OneShot) if tonal && clarity >= TONAL_CLARITY => {
            let key = audio.note.map(|pitch| Key {
                pitch: pitch % 12,
                mode: Mode::Unspecified,
            });
            (key, (clarity.clamp(0.0, 1.0) * 254.0).round() as u8)
        }
        _ => (None, 0),
    };
    let key_conf = if key.is_some() { key_conf } else { 0 };
    Tags {
        kind,
        primary,
        categories,
        bpm,
        key,
        key_conf,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::features::{extract, synth};
    use crate::library::naming::{Category as C, Kind, Mode, name_tags, names_only};

    fn feats(x: &[f32]) -> Features {
        extract(x, synth::RATE)
    }

    fn top(s: &[f32; 17]) -> (C, f32) {
        C::ALL
            .iter()
            .map(|&c| (c, s[c as usize]))
            .fold((C::Fx, -1.0), |a, b| if b.1 > a.1 { b } else { a })
    }

    fn set(cs: &[C]) -> CategorySet {
        let mut s = CategorySet::empty();
        for &c in cs {
            s.insert(c);
        }
        s
    }

    fn scores(pairs: &[(C, f32)]) -> [f32; 17] {
        let mut s = [0.0; 17];
        for &(c, v) in pairs {
            s[c as usize] = v;
        }
        s
    }

    fn audio(f: Features, bpm: Option<f32>) -> AudioResult {
        AudioResult {
            features: f,
            bpm,
            key: None,
            key_conf: 0,
            note: None,
        }
    }

    #[test]
    fn rules_on_synth_signals() {
        for (sig, want) in [
            (synth::kick(), C::Kick),
            (synth::hat(), C::HiHat),
            (synth::bass_808(), C::Bass808),
        ] {
            let s = rule_scores(&feats(&sig));
            let (c, v) = top(&s);
            assert_eq!(c, want, "{s:?}");
            assert!(v >= 0.6, "{want:?} {v}");
        }
        let (k, conf) = rule_kind(&feats(&synth::click_loop(120.0, 4)));
        assert_eq!(k, Kind::Loop);
        assert!(conf >= 0.6, "{conf}");
        let (k, conf) = rule_kind(&feats(&synth::kick()));
        assert_eq!(k, Kind::OneShot);
        assert!(conf >= 0.6, "{conf}");
    }

    #[test]
    fn rules_abstain_on_silence() {
        assert!(rule_scores(&Features::default()).iter().all(|&v| v == 0.0));
        assert_eq!(rule_kind(&Features::default()).0, Kind::Unknown);
        assert!(rule_scores(&feats(&vec![0.0; 44_100])).iter().all(|&v| v == 0.0));
    }

    #[test]
    fn model_learns_two_clusters() {
        let around = |centre: f32, i: usize| {
            let mut a = [0.0; FEATURE_COUNT];
            for (j, v) in a.iter_mut().enumerate() {
                let jitter = ((i * 7 + j * 13) % 10) as f32 / 10.0 - 0.45;
                *v = centre + jitter * 0.3;
            }
            a[5] = -6.0; // a feature with no variance at all
            Features::from_array(a)
        };
        let kicks: Vec<Features> = (0..50).map(|i| around(1.0, i)).collect();
        let snares: Vec<Features> = (0..50).map(|i| around(3.0, i)).collect();
        let hats: Vec<Features> = (0..39).map(|i| around(5.0, i)).collect();
        let examples = kicks
            .iter()
            .map(|f| (f, CategorySet::only(C::Kick)))
            .chain(snares.iter().map(|f| (f, CategorySet::only(C::Snare))))
            .chain(hats.iter().map(|f| (f, CategorySet::only(C::HiHat))));
        let m = Model::fit(examples);
        let p = m.probs(&around(1.05, 3));
        assert!(p[C::Kick as usize].unwrap() > 0.9, "{p:?}");
        assert!(p[C::Snare as usize].unwrap() < 0.1);
        assert_eq!(p[C::HiHat as usize], None);
        assert!(p.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn model_says_nothing_about_silence() {
        let hum = |i: usize| {
            let mut a = [0.0; FEATURE_COUNT];
            a[0] = 3.0;
            a[4] = -40.0 - i as f32 * 0.1;
            a[5] = -30.0;
            Features::from_array(a)
        };
        let vocals: Vec<Features> = (0..50).map(hum).collect();
        let kicks = vec![feats(&synth::kick()); 50];
        let m = Model::fit(
            vocals
                .iter()
                .map(|f| (f, CategorySet::only(C::Vocal)))
                .chain(kicks.iter().map(|f| (f, CategorySet::only(C::Kick)))),
        );
        let silent = feats(&vec![0.0; 3 * synth::RATE as usize]);
        assert!(audio_scores(&silent, Some(&m)).iter().all(|&v| v == 0.0));
    }

    #[test]
    fn names_win_and_tags_union() {
        let f = Features::default();
        let n = name_tags("Kicks/Kick 1.wav");
        let t = merge(
            &n,
            &audio(f, None),
            &scores(&[(C::HiHat, 0.9)]),
            (Kind::Unknown, 0.0),
        );
        assert_eq!(t.categories, set(&[C::Kick]));
        assert_eq!(t.primary, Some(C::Kick));

        let n = name_tags("Unsorted/thing.wav");
        let t = merge(
            &n,
            &audio(f, None),
            &scores(&[(C::Snare, 0.7), (C::Clap, 0.6)]),
            (Kind::Unknown, 0.0),
        );
        assert_eq!(t.categories, set(&[C::Snare, C::Clap]));
        assert_eq!(t.primary, Some(C::Snare));

        let n = name_tags("Snares/x.wav");
        let t = merge(
            &n,
            &audio(f, None),
            &scores(&[(C::Clap, 0.7)]),
            (Kind::Unknown, 0.0),
        );
        assert_eq!(t.categories, set(&[C::Snare, C::Clap]));
        assert_eq!(t.primary, Some(C::Snare));

        // A runner-up from another family does not join.
        let n = name_tags("Unsorted/thing.wav");
        let t = merge(
            &n,
            &audio(f, None),
            &scores(&[(C::Snare, 0.7), (C::Pad, 0.65)]),
            (Kind::Unknown, 0.0),
        );
        assert_eq!(t.categories, set(&[C::Snare]));

        for p in ["Kicks/Kick 1.wav", "Pack/Loops 140 BPM/x Am.wav", "nothing.wav"] {
            let n = name_tags(p);
            assert_eq!(combine(&n, None, None), names_only(&n), "{p}");
        }
    }

    #[test]
    fn kind_and_bpm_precedence() {
        let loop_f = feats(&synth::click_loop(120.0, 4));
        let n = name_tags("Loops 140 BPM/x.wav");
        let t = combine(&n, Some(&audio(loop_f, Some(92.0))), None);
        assert_eq!((t.kind, t.bpm), (Kind::Loop, Some(140)));

        let n = name_tags("misc/x.wav");
        let t = combine(&n, Some(&audio(loop_f, Some(121.6))), None);
        assert_eq!((t.kind, t.bpm), (Kind::Loop, Some(122)));

        // A one-shot gets no tempo from audio, but a tonal one gets its note.
        let n = name_tags("misc/y.wav");
        let mut a = audio(feats(&synth::bass_808()), Some(100.0));
        a.note = Some(9);
        let t = combine(&n, Some(&a), None);
        assert_eq!(t.kind, Kind::OneShot);
        assert_eq!(t.bpm, None);
        assert_eq!(t.key.map(|k| (k.pitch, k.mode)), Some((9, Mode::Unspecified)));
    }

    #[test]
    fn key_confidence() {
        let loop_f = feats(&synth::click_loop(120.0, 4));
        let mut a = audio(loop_f, Some(120.0));
        a.key = Some(Key {
            pitch: 2,
            mode: Mode::Minor,
        });
        a.key_conf = 180;
        // A key in the name is sure, and wins over the audio.
        let t = combine(&name_tags("Loops/Pad_Am_120bpm.wav"), Some(&a), None);
        assert_eq!((t.key.map(|k| k.pitch), t.key_conf), (Some(9), NAME_SURE));
        // Otherwise a tonal loop takes the audio's key and confidence.
        let t = combine(&name_tags("Loops/Pad_120bpm.wav"), Some(&a), None);
        assert_eq!((t.key.map(|k| k.pitch), t.key_conf), (Some(2), 180));
        // Drums get no key.
        let t = combine(&name_tags("Loops/Kick_Loop_120bpm.wav"), Some(&a), None);
        assert_eq!((t.key, t.key_conf), (None, 0));
    }
}
