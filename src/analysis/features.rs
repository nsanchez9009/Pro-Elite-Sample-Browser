//! A fixed set of numbers describing how a sound behaves: envelope, spectrum,
//! pitch and rhythm. Classification works on these, never on raw audio.

use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};

/// Mel-frequency cepstral coefficients kept (c1..c13; c0 is just level).
pub const MFCC: usize = 13;

pub const FEATURE_COUNT: usize = 24 + MFCC;

const MEL_BANDS: usize = 26;

/// Upper edges of the energy bands, in Hz; the last band runs to Nyquist.
pub const BAND_EDGES: [f32; 4] = [60.0, 250.0, 1000.0, 5000.0];

const FFT: usize = 2048;
const HOP: usize = 512;
/// Levels at or below this count as nothing at all.
const FLOOR_DB: f32 = -100.0;
const SILENCE: f32 = 0.001; // -60 dBFS
/// Shorter than this there is nothing worth measuring.
const MIN_DURATION: f32 = 0.02;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Features {
    pub duration_s: f32,
    /// From first reaching -20 dB of the peak to first reaching -3 dB.
    pub attack_s: f32,
    /// From the end of the attack to the last moment above -40 dB of the peak.
    pub decay_s: f32,
    /// Share of the file that is silent at the end (below -60 dBFS).
    pub tail_silence: f32,
    pub rms_db: f32,
    pub peak_db: f32,
    /// Energy share below 60, 60–250, 250–1k, 1k–5k and above 5k Hz.
    pub band: [f32; 5],
    pub centroid_hz: f32,
    /// Frequency below which 85 % of the energy lies.
    pub rolloff_hz: f32,
    /// 0 = pure tones, about 0.5 and up = noise.
    pub flatness: f32,
    /// Mean spectral change per frame.
    pub flux: f32,
    /// Zero crossings per sample.
    pub zcr: f32,
    /// Fundamental frequency, 0 when unpitched.
    pub f0_hz: f32,
    /// 0..1, how clearly pitched.
    pub pitch_clarity: f32,
    /// Semitones the pitch falls over the first 150 ms (kicks, 808s).
    pub pitch_drop_st: f32,
    pub onset_count: f32,
    /// Onsets per second.
    pub onset_rate: f32,
    /// 0..1, how evenly spaced the onsets are.
    pub onset_regularity: f32,
    /// 0..1, share of the sounding part within 20 dB of the peak.
    pub level_evenness: f32,
    /// 0..1, how well the onsets sit on a 16th-note grid of a whole-bar
    /// tempo (4/4, 70–180 BPM).
    pub loop_fit: f32,
    /// Spectral shape (timbre): energy-weighted mean MFCCs c1..c13 over the
    /// sounding frames. Independent of level.
    pub mfcc: [f32; MFCC],
}

impl Features {
    pub fn to_array(self) -> [f32; FEATURE_COUNT] {
        let f = self;
        let m = f.mfcc;
        [
            f.duration_s,
            f.attack_s,
            f.decay_s,
            f.tail_silence,
            f.rms_db,
            f.peak_db,
            f.band[0],
            f.band[1],
            f.band[2],
            f.band[3],
            f.band[4],
            f.centroid_hz,
            f.rolloff_hz,
            f.flatness,
            f.flux,
            f.zcr,
            f.f0_hz,
            f.pitch_clarity,
            f.pitch_drop_st,
            f.onset_count,
            f.onset_rate,
            f.onset_regularity,
            f.level_evenness,
            f.loop_fit,
            m[0],
            m[1],
            m[2],
            m[3],
            m[4],
            m[5],
            m[6],
            m[7],
            m[8],
            m[9],
            m[10],
            m[11],
            m[12],
        ]
    }

    pub fn from_array(a: [f32; FEATURE_COUNT]) -> Self {
        Self {
            duration_s: a[0],
            attack_s: a[1],
            decay_s: a[2],
            tail_silence: a[3],
            rms_db: a[4],
            peak_db: a[5],
            band: [a[6], a[7], a[8], a[9], a[10]],
            centroid_hz: a[11],
            rolloff_hz: a[12],
            flatness: a[13],
            flux: a[14],
            zcr: a[15],
            f0_hz: a[16],
            pitch_clarity: a[17],
            pitch_drop_st: a[18],
            onset_count: a[19],
            onset_rate: a[20],
            onset_regularity: a[21],
            level_evenness: a[22],
            loop_fit: a[23],
            mfcc: std::array::from_fn(|i| a[24 + i]),
        }
    }
}

/// Measures `mono` (one channel at `rate` Hz). Never panics; every field is
/// finite, and silence or very short input gives mostly zeros.
pub fn extract(mono: &[f32], rate: u32) -> Features {
    let mut f = Features {
        duration_s: if rate == 0 {
            0.0
        } else {
            mono.len() as f32 / rate as f32
        },
        rms_db: FLOOR_DB,
        peak_db: FLOOR_DB,
        ..Features::default()
    };
    let peak = mono
        .iter()
        .fold(0.0_f32, |m, s| if s.is_finite() { m.max(s.abs()) } else { m });
    if rate == 0 || peak <= 1e-5 {
        return f;
    }
    let energy: f64 = mono.iter().map(|&s| f64::from(clean(s)).powi(2)).sum();
    f.peak_db = db(peak);
    f.rms_db = db((energy / mono.len() as f64).sqrt() as f32);
    if f.duration_s < MIN_DURATION {
        return sanitize(f);
    }

    let env = Envelope::new(mono, rate, peak);
    env.fill(&mut f);
    let flux = spectrum(mono, rate, &mut f);
    pitch(mono, rate, env.peak_sample(), &mut f);
    rhythm(&flux, &env, rate, &mut f);
    sanitize(f)
}

fn clean(s: f32) -> f32 {
    if s.is_finite() { s } else { 0.0 }
}

fn db(x: f32) -> f32 {
    (20.0 * x.max(1e-5).log10()).max(FLOOR_DB)
}

fn sanitize(f: Features) -> Features {
    let mut a = f.to_array();
    for v in &mut a {
        if !v.is_finite() {
            *v = 0.0;
        }
    }
    Features::from_array(a)
}

// ---------------------------------------------------------------------------
// Envelope: peak level per millisecond.

struct Envelope {
    blocks: Vec<f32>,
    block_len: usize,
    block_s: f32,
    peak: f32,
    peak_block: usize,
}

impl Envelope {
    fn new(mono: &[f32], rate: u32, peak: f32) -> Self {
        let block_len = (rate as usize / 1000).max(1);
        let blocks: Vec<f32> = mono
            .chunks(block_len)
            .map(|c| c.iter().fold(0.0_f32, |m, s| m.max(clean(*s).abs())))
            .collect();
        let peak_block = blocks
            .iter()
            .enumerate()
            .fold(
                (0, 0.0_f32),
                |(bi, bv), (i, &v)| if v > bv { (i, v) } else { (bi, bv) },
            )
            .0;
        Self {
            blocks,
            block_len,
            block_s: block_len as f32 / rate as f32,
            peak,
            peak_block,
        }
    }

    fn peak_sample(&self) -> usize {
        self.peak_block * self.block_len
    }

    fn fill(&self, f: &mut Features) {
        let n = self.blocks.len();
        let first = self
            .blocks
            .iter()
            .position(|&v| v >= self.peak * 0.1)
            .unwrap_or(0);
        let audible = self
            .blocks
            .iter()
            .rposition(|&v| v >= self.peak * 0.01)
            .unwrap_or(0);
        let sounding = self.blocks.iter().rposition(|&v| v >= SILENCE).unwrap_or(0);
        let top = self
            .blocks
            .iter()
            .position(|&v| v >= self.peak * 0.708)
            .unwrap_or(first);
        f.attack_s = top.saturating_sub(first) as f32 * self.block_s;
        f.decay_s = audible.saturating_sub(top) as f32 * self.block_s;
        f.tail_silence = (n - 1 - sounding.min(n - 1)) as f32 / n as f32;
        let span = &self.blocks[first..=audible.max(first)];
        f.level_evenness = span.iter().filter(|&&v| v >= self.peak * 0.1).count() as f32 / span.len() as f32;
    }

    /// Whether the level really jumps at `sample` (by 2 dB or more against
    /// the moment before), so that wobbles in a steady or fading tone don't
    /// count as new hits.
    fn rises_at(&self, sample: usize, rate: u32) -> bool {
        let ms = |x: usize| x * rate as usize / 1000 / self.block_len;
        let b = sample / self.block_len;
        let max_of = |r: std::ops::Range<usize>| {
            let r = r.start.min(self.blocks.len())..r.end.min(self.blocks.len());
            self.blocks[r].iter().fold(0.0_f32, |m, &v| m.max(v))
        };
        let after = max_of(b..b + ms(30).max(1));
        let before = max_of(b.saturating_sub(ms(40))..b.saturating_sub(ms(10)));
        after >= before * 1.25
    }

    /// The first moment in samples `from..from + len` where the level gets
    /// within 6 dB of its highest point there: a precise onset time.
    fn rise_in(&self, from: usize, len: usize) -> usize {
        let a = from / self.block_len;
        let b = ((from + len) / self.block_len + 1).min(self.blocks.len());
        if a >= b {
            return from;
        }
        let top = self.blocks[a..b].iter().fold(0.0_f32, |m, &v| m.max(v));
        let i = self.blocks[a..b]
            .iter()
            .position(|&v| v >= top * 0.5)
            .unwrap_or(0);
        (a + i) * self.block_len
    }
}

// ---------------------------------------------------------------------------
// Spectrum: STFT with a Hann window.

/// Fills the spectral fields and returns the onset-strength curve (positive
/// log-magnitude flux per frame).
fn spectrum(mono: &[f32], rate: u32, f: &mut Features) -> Vec<f32> {
    let fft: Arc<dyn RealToComplex<f32>> = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let window: Vec<f32> = (0..FFT)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos())
        .collect();
    let bins = FFT / 2 + 1;
    let hz_per_bin = rate as f32 / FFT as f32;
    let mut input = fft.make_input_vec();
    let mut output = fft.make_output_vec();
    let mut scratch = fft.make_scratch_vec();

    let mut avg = vec![0.0_f64; bins];
    let mut prev_log = vec![0.0_f32; bins];
    let mut flux_curve = Vec::new();
    let (mut flat_sum, mut flat_weight) = (0.0_f64, 0.0_f64);
    let mut power = vec![0.0_f32; bins];
    let mel = MelBank::new(rate, bins);
    let mut mfcc_sum = [0.0_f64; MFCC];

    let frames = if mono.len() <= FFT {
        1
    } else {
        (mono.len() - FFT) / HOP + 1
    };
    for fr in 0..frames {
        let start = fr * HOP;
        for (i, x) in input.iter_mut().enumerate() {
            *x = mono.get(start + i).map_or(0.0, |&s| clean(s)) * window[i];
        }
        if fft
            .process_with_scratch(&mut input, &mut output, &mut scratch)
            .is_err()
        {
            continue;
        }
        let mut frame_energy = 0.0_f64;
        let mut flux = 0.0_f32;
        for (k, c) in output.iter().enumerate() {
            let p = c.norm_sqr();
            power[k] = p;
            avg[k] += f64::from(p);
            frame_energy += f64::from(p);
            let l = (1.0 + 100.0 * p.sqrt()).ln();
            flux += (l - prev_log[k]).max(0.0);
            prev_log[k] = l;
        }
        flux_curve.push(flux);
        if frame_energy > 1e-9 {
            flat_sum += f64::from(local_flatness(&power)) * frame_energy;
            flat_weight += frame_energy;
            for (acc, c) in mfcc_sum.iter_mut().zip(mel.cepstrum(&power, frame_energy)) {
                *acc += f64::from(c) * frame_energy;
            }
        }
    }

    let total: f64 = avg.iter().sum();
    if total > 0.0 {
        let mut band = [0.0_f64; 5];
        let mut centroid = 0.0_f64;
        for (k, &p) in avg.iter().enumerate() {
            let hz = k as f32 * hz_per_bin;
            let b = BAND_EDGES.iter().position(|&e| hz < e).unwrap_or(4);
            band[b] += p;
            centroid += f64::from(hz) * p;
        }
        for (dst, src) in f.band.iter_mut().zip(band) {
            *dst = (src / total) as f32;
        }
        f.centroid_hz = (centroid / total) as f32;
        let mut acc = 0.0;
        let k85 = avg
            .iter()
            .position(|&p| {
                acc += p;
                acc >= 0.85 * total
            })
            .unwrap_or(bins - 1);
        f.rolloff_hz = k85 as f32 * hz_per_bin;
    }
    if flat_weight > 0.0 {
        f.flatness = (flat_sum / flat_weight) as f32;
        for (dst, acc) in f.mfcc.iter_mut().zip(mfcc_sum) {
            *dst = (acc / flat_weight) as f32;
        }
    }
    f.flux = flux_curve.iter().sum::<f32>() / (flux_curve.len() * bins) as f32;
    let crossings = mono.windows(2).filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0)).count();
    f.zcr = crossings as f32 / mono.len() as f32;
    flux_curve
}

/// Triangular mel filters from 30 Hz to 16 kHz (or Nyquist).
struct MelBank {
    /// Per band: (first bin, weights).
    bands: Vec<(usize, Vec<f32>)>,
}

impl MelBank {
    fn new(rate: u32, bins: usize) -> Self {
        let mel = |hz: f32| 2595.0 * (1.0 + hz / 700.0).log10();
        let hz = |m: f32| 700.0 * (10f32.powf(m / 2595.0) - 1.0);
        let hz_per_bin = rate as f32 / ((bins - 1) * 2) as f32;
        let (lo, hi) = (mel(30.0), mel(16_000.0_f32.min(rate as f32 / 2.0)));
        let edges: Vec<f32> = (0..MEL_BANDS + 2)
            .map(|i| hz(lo + (hi - lo) * i as f32 / (MEL_BANDS + 1) as f32) / hz_per_bin)
            .collect();
        let bands = (0..MEL_BANDS)
            .map(|b| {
                let (l, c, r) = (edges[b], edges[b + 1], edges[b + 2]);
                let first = l.floor().max(0.0) as usize;
                let last = (r.ceil() as usize).min(bins - 1);
                let w = (first..=last)
                    .map(|k| {
                        let k = k as f32;
                        if k <= c {
                            (k - l) / (c - l).max(1e-6)
                        } else {
                            (r - k) / (r - c).max(1e-6)
                        }
                        .max(0.0)
                    })
                    .collect();
                (first, w)
            })
            .collect();
        Self { bands }
    }

    /// c1..c13 of one power spectrum. The log floor is relative to the
    /// frame's energy, so the result doesn't depend on level.
    fn cepstrum(&self, power: &[f32], frame_energy: f64) -> [f32; MFCC] {
        let floor = (frame_energy * 1e-8) as f32 + f32::MIN_POSITIVE;
        let logs: Vec<f32> = self
            .bands
            .iter()
            .map(|(first, w)| {
                let e: f32 = w.iter().zip(&power[*first..]).map(|(a, p)| a * p).sum();
                (e + floor).ln()
            })
            .collect();
        let m = MEL_BANDS as f32;
        std::array::from_fn(|i| {
            let n = (i + 1) as f32;
            let sum: f32 = logs
                .iter()
                .enumerate()
                .map(|(j, l)| l * (std::f32::consts::PI * n * (j as f32 + 0.5) / m).cos())
                .sum();
            sum * (2.0 / m).sqrt()
        })
    }
}

/// Noisiness that ignores the overall tilt of the spectrum: the ratio of
/// geometric to arithmetic mean within groups of 16 bins, weighted by each
/// group's energy. Noise gives about 0.5, harmonic sounds much less.
fn local_flatness(power: &[f32]) -> f32 {
    let (mut sum, mut weight) = (0.0_f64, 0.0_f64);
    for chunk in power[1..].chunks(16) {
        let arith = chunk.iter().map(|&p| f64::from(p)).sum::<f64>() / chunk.len() as f64;
        if arith <= 1e-12 {
            continue;
        }
        let geo =
            (chunk.iter().map(|&p| (f64::from(p) + 1e-12).ln()).sum::<f64>() / chunk.len() as f64).exp();
        sum += geo / arith * arith;
        weight += arith;
    }
    if weight > 0.0 { (sum / weight) as f32 } else { 0.0 }
}

// ---------------------------------------------------------------------------
// Pitch: YIN on a decimated copy, over 500 ms from the peak.

const YIN_RATE: f32 = 11_025.0;
const F0_MIN: f32 = 50.0;
const F0_MAX: f32 = 2000.0;

fn pitch(mono: &[f32], rate: u32, peak_sample: usize, f: &mut Features) {
    let d = ((rate as f32 / YIN_RATE).round() as usize).max(1);
    let sr = rate as f32 / d as f32;
    let end = (peak_sample + (0.6 * rate as f32) as usize).min(mono.len());
    let x: Vec<f32> = mono[peak_sample.min(end)..end]
        .chunks(d)
        .map(|c| c.iter().map(|&s| clean(s)).sum::<f32>() / c.len() as f32)
        .collect();
    let max_lag = (sr / F0_MIN) as usize;
    let min_lag = ((sr / F0_MAX) as usize).max(2);
    let w = (sr * 0.03) as usize;
    let hop = (sr * 0.01) as usize;
    if x.len() < w + max_lag || hop == 0 {
        return;
    }
    let level = x.iter().fold(0.0_f32, |m, s| m.max(s.abs()));

    let mut frames: Vec<(f32, f32, f32)> = Vec::new(); // (time s, f0, clarity)
    let mut diff = vec![0.0_f32; max_lag + 1];
    let mut start = 0;
    while start + w + max_lag <= x.len() && start as f32 / sr < 0.5 {
        let frame = &x[start..start + w + max_lag];
        let loud = frame[..w].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        if loud >= level * 0.05
            && let Some((f0, clarity)) = yin(frame, w, min_lag, max_lag, sr, &mut diff)
        {
            frames.push((start as f32 / sr, f0, clarity));
        }
        start += hop;
    }
    if frames.is_empty() {
        return;
    }
    let mut clar: Vec<f32> = frames.iter().map(|fr| fr.2).collect();
    f.pitch_clarity = median(&mut clar);
    let confident: Vec<(f32, f32)> = frames
        .iter()
        .filter(|fr| fr.2 >= 0.5)
        .map(|fr| (fr.0, fr.1))
        .collect();
    if confident.is_empty() {
        return;
    }
    let mut f0s: Vec<f32> = confident.iter().map(|c| c.1).collect();
    f.f0_hz = median(&mut f0s);
    let (t0, first) = confident[0];
    if let Some(&(_, later)) = confident
        .iter()
        .min_by(|a, b| ((a.0 - t0 - 0.15).abs()).total_cmp(&(b.0 - t0 - 0.15).abs()))
        .filter(|c| c.0 - t0 > 0.1)
    {
        f.pitch_drop_st = 12.0 * (first / later).log2();
    }
}

/// One YIN frame: `frame` holds `w + max_lag` samples. Returns (f0, clarity).
fn yin(
    frame: &[f32],
    w: usize,
    min_lag: usize,
    max_lag: usize,
    sr: f32,
    diff: &mut [f32],
) -> Option<(f32, f32)> {
    for (tau, d) in diff.iter_mut().enumerate().skip(1) {
        *d = (0..w).map(|i| (frame[i] - frame[i + tau]).powi(2)).sum();
    }
    // Cumulative mean normalized difference.
    let mut running = 0.0;
    let mut cmnd = vec![1.0_f32; max_lag + 1];
    for tau in 1..=max_lag {
        running += diff[tau];
        cmnd[tau] = if running > 0.0 {
            diff[tau] * tau as f32 / running
        } else {
            1.0
        };
    }
    let mut tau = (min_lag..=max_lag)
        .find(|&t| cmnd[t] < 0.15)
        .or_else(|| (min_lag..=max_lag).min_by(|&a, &b| cmnd[a].total_cmp(&cmnd[b])))?;
    while tau < max_lag && cmnd[tau + 1] < cmnd[tau] {
        tau += 1;
    }
    // Parabolic interpolation around the minimum.
    let refined = if tau > 1 && tau < max_lag {
        let (a, b, c) = (cmnd[tau - 1], cmnd[tau], cmnd[tau + 1]);
        let den = a - 2.0 * b + c;
        if den.abs() > 1e-9 {
            tau as f32 + 0.5 * (a - c) / den
        } else {
            tau as f32
        }
    } else {
        tau as f32
    };
    let clarity = (1.0 - cmnd[tau]).clamp(0.0, 1.0);
    Some((sr / refined, clarity))
}

fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_unstable_by(f32::total_cmp);
    v[v.len() / 2]
}

// ---------------------------------------------------------------------------
// Rhythm: onsets from spectral flux, then how they line up.

fn rhythm(flux: &[f32], env: &Envelope, rate: u32, f: &mut Features) {
    let onsets = onset_times(flux, env, rate);
    f.onset_count = onsets.len() as f32;
    f.onset_rate = if f.duration_s > 0.0 {
        f.onset_count / f.duration_s
    } else {
        0.0
    };
    f.onset_regularity = regularity(&onsets);
    f.loop_fit = grid_fit(&onsets, f.duration_s);
}

/// Onset times in seconds.
fn onset_times(flux: &[f32], env: &Envelope, rate: u32) -> Vec<f32> {
    let max = flux.iter().fold(0.0_f32, |m, &v| m.max(v));
    if max <= 0.0 {
        return Vec::new();
    }
    let min_gap = ((0.05 * rate as f32) / HOP as f32).ceil() as usize;
    let mut out = Vec::new();
    let mut last: Option<usize> = None;
    let mut window = Vec::with_capacity(21);
    for i in 0..flux.len() {
        let v = flux[i];
        let lo = i.saturating_sub(10);
        let hi = (i + 10).min(flux.len() - 1);
        window.clear();
        window.extend_from_slice(&flux[lo..=hi]);
        let threshold = median(&mut window) * 1.5 + 0.1 * max;
        let is_peak = v > threshold && (i == 0 || v >= flux[i - 1]) && flux.get(i + 1).is_none_or(|&n| v > n);
        if is_peak && last.is_none_or(|l| i - l >= min_gap) {
            last = Some(i);
            let sample = env.rise_in(i * HOP, FFT);
            if env.rises_at(sample, rate) {
                out.push(sample as f32 / rate as f32);
            }
        }
    }
    out
}

/// Share of inter-onset intervals that are simple multiples of the median one.
fn regularity(onsets: &[f32]) -> f32 {
    if onsets.len() < 3 {
        return 0.0;
    }
    let iois: Vec<f32> = onsets.windows(2).map(|w| w[1] - w[0]).collect();
    let m = median(&mut iois.clone());
    if m <= 0.0 {
        return 0.0;
    }
    let regular = iois
        .iter()
        .filter(|&&ioi| {
            let r = ioi / m;
            [0.5, 1.0, 1.5, 2.0, 3.0, 4.0]
                .iter()
                .any(|&k| (r - k).abs() < 0.1 * k.max(1.0))
        })
        .count();
    regular as f32 / iois.len() as f32
}

/// How well onsets sit on the 16th-note grid of the best whole-bar tempo.
fn grid_fit(onsets: &[f32], duration: f32) -> f32 {
    if onsets.len() < 4 || duration <= 0.0 {
        return 0.0;
    }
    let t0 = onsets[0];
    let mut best = 0.0_f32;
    for bars in 1..=32 {
        let bpm = bars as f32 * 4.0 * 60.0 / duration;
        if !(70.0..=180.0).contains(&bpm) {
            continue;
        }
        let grid = 60.0 / bpm / 4.0;
        let score = onsets
            .iter()
            .map(|&t| {
                let x = (t - t0) / grid;
                1.0 - 2.0 * (x - x.round()).abs()
            })
            .sum::<f32>()
            / onsets.len() as f32;
        best = best.max(score);
    }
    best
}

/// Test signals shared by the analysis tests.
#[cfg(test)]
pub(crate) mod synth {
    use std::f32::consts::TAU;

    pub const RATE: u32 = 44_100;

    fn secs(n: f32) -> usize {
        (n * RATE as f32) as usize
    }

    /// Cheap deterministic white noise in -1..1.
    pub fn noise(len: usize, mut seed: u32) -> Vec<f32> {
        (0..len)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as f32 / u32::MAX as f32 * 2.0 - 1.0
            })
            .collect()
    }

    /// 300 ms sine sweeping 150 -> 50 Hz with a fast decay.
    pub fn kick() -> Vec<f32> {
        let n = secs(0.3);
        let mut phase = 0.0_f32;
        (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let f = 150.0 * (50.0_f32 / 150.0).powf(t / 0.3);
                phase += TAU * f / RATE as f32;
                0.9 * phase.sin() * (-t / 0.08).exp()
            })
            .collect()
    }

    /// 80 ms of noise with everything below ~6 kHz removed.
    pub fn hat() -> Vec<f32> {
        let raw = noise(secs(0.08), 7);
        // Differencing three times is a steep enough high-pass for a test.
        let mut x = raw;
        for _ in 0..3 {
            let mut prev = 0.0;
            for s in &mut x {
                let cur = *s;
                *s = cur - prev;
                prev = cur;
            }
        }
        let peak = x.iter().fold(0.0_f32, |m, s| m.max(s.abs())).max(1e-9);
        x.iter()
            .enumerate()
            .map(|(i, s)| 0.8 * s / peak * (-(i as f32) / RATE as f32 / 0.02).exp())
            .collect()
    }

    /// 1.5 s of 55 Hz with a slow decay.
    pub fn bass_808() -> Vec<f32> {
        (0..secs(1.5))
            .map(|i| {
                let t = i as f32 / RATE as f32;
                0.8 * (TAU * 55.0 * t).sin() * (-t / 1.2).exp()
            })
            .collect()
    }

    /// `bars` bars of 4/4 at `bpm` with a 5 ms click on every beat.
    pub fn click_loop(bpm: f32, bars: usize) -> Vec<f32> {
        let beat = 60.0 / bpm;
        let n = secs(beat * 4.0 * bars as f32);
        let click = noise(secs(0.005), 3);
        let mut out = vec![0.0; n];
        for b in 0..bars * 4 {
            let start = secs(beat * b as f32);
            for (j, c) in click.iter().enumerate() {
                if let Some(o) = out.get_mut(start + j) {
                    *o = 0.9 * c;
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;

    #[test]
    fn kick_like() {
        let f = extract(&kick(), RATE);
        assert!(f.band[0] + f.band[1] > 0.8, "{f:?}");
        assert!(f.pitch_drop_st > 6.0, "{f:?}");
        assert!(f.attack_s < 0.01, "{f:?}");
    }

    #[test]
    fn hat_like() {
        let f = extract(&hat(), RATE);
        assert!(f.band[4] > 0.7, "{f:?}");
        assert!(f.flatness > 0.3, "{f:?}");
        assert!(f.duration_s < 0.1, "{f:?}");
    }

    #[test]
    fn bass_808_pitch() {
        let f = extract(&bass_808(), RATE);
        assert!((f.f0_hz - 55.0).abs() < 3.0, "{f:?}");
        assert!(f.pitch_clarity > 0.8, "{f:?}");
    }

    #[test]
    fn click_loop_rhythm() {
        let f = extract(&click_loop(120.0, 4), RATE);
        assert!((f.onset_count - 16.0).abs() <= 1.0, "{f:?}");
        assert!(f.onset_regularity > 0.8, "{f:?}");
        assert!(f.loop_fit > 0.9, "{f:?}");
    }

    #[test]
    fn silence_and_empty() {
        for input in [vec![0.0; 44_100], Vec::new(), vec![0.5; 3]] {
            let f = extract(&input, RATE);
            assert!(f.to_array().iter().all(|v| v.is_finite()), "{f:?}");
            assert_eq!(f.onset_count, 0.0);
        }
    }

    #[test]
    fn mfcc_describes_timbre_not_level() {
        let k = extract(&kick(), RATE);
        let quiet: Vec<f32> = kick().iter().map(|s| s * 0.25).collect();
        let q = extract(&quiet, RATE);
        for i in 0..MFCC {
            assert!(
                (k.mfcc[i] - q.mfcc[i]).abs() < 0.05,
                "c{}: {} vs {}",
                i + 1,
                k.mfcc[i],
                q.mfcc[i]
            );
        }
        let h = extract(&hat(), RATE);
        let d: f32 = k
            .mfcc
            .iter()
            .zip(&h.mfcc)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f32>()
            .sqrt();
        assert!(d > 5.0, "kick and hat too alike: {d}");
        assert!(
            k.mfcc
                .iter()
                .chain(&h.mfcc)
                .all(|v| v.is_finite() && v.abs() < 40.0),
            "{:?} {:?}",
            k.mfcc,
            h.mfcc
        );
    }

    #[test]
    fn array_round_trip() {
        let f = extract(&kick(), RATE);
        assert_eq!(Features::from_array(f.to_array()), f);
    }
}
