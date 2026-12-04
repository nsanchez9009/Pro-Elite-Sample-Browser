//! Constant-Q spectrogram as KeyNet was trained on: librosa's `cqt` with
//! 105 bins, 24 per octave from 65 Hz, a hop of 0.2 s, then `log1p`.

use std::cell::RefCell;
use std::f64::consts::TAU;
use std::rc::Rc;

/// Frequency bins: 4.4 octaves from 65 Hz (C2) to about 1.3 kHz.
pub const BINS: usize = 105;
const PER_OCTAVE: f64 = 24.0;
const FMIN_HZ: f64 = 65.0;
/// Frames per second (a hop of 0.2 s).
const FRAMES_PER_S: f64 = 5.0;
/// The rate librosa's magnitudes were computed at; other rates are scaled
/// to match, so files need no resampling.
const REF_RATE: f64 = 44_100.0;
/// Below this the top bins would pass the Nyquist frequency.
const MIN_RATE: u32 = 4_000;

/// One bin's filter: a Hann-windowed complex sinusoid, centred on the frame.
struct Band {
    re: Vec<f32>,
    im: Vec<f32>,
    /// Where the filter starts, relative to the frame's centre sample.
    start: isize,
    /// L1 normalization and librosa's length scaling, together.
    gain: f32,
}

fn bands(rate: u32) -> Vec<Band> {
    let rate = f64::from(rate);
    let r = 2.0_f64.powf(2.0 / PER_OCTAVE);
    let q = (r + 1.0) / (r - 1.0);
    (0..BINS)
        .map(|k| {
            let f = FMIN_HZ * 2.0_f64.powf(k as f64 / PER_OCTAVE);
            let len = q * rate / f;
            // As librosa: np.arange(-len // 2, len // 2).
            let start = (-len / 2.0).floor() as isize;
            let end = (len / 2.0).floor() as isize;
            let n = (end - start) as usize;
            let (mut re, mut im, mut l1) = (Vec::with_capacity(n), Vec::with_capacity(n), 0.0);
            for (j, t) in (start..end).enumerate() {
                let w = 0.5 - 0.5 * (TAU * j as f64 / n as f64).cos();
                let phase = TAU * f * t as f64 / rate;
                re.push((w * phase.cos()) as f32);
                im.push((w * phase.sin()) as f32);
                l1 += w;
            }
            Band {
                re,
                im,
                start,
                gain: (len.sqrt() * (REF_RATE / rate).sqrt() / l1) as f32,
            }
        })
        .collect()
}

thread_local! {
    /// The filters for the last rate used on this thread.
    static BANDS: RefCell<Option<(u32, Rc<Vec<Band>>)>> = const { RefCell::new(None) };
}

fn bands_for(rate: u32) -> Rc<Vec<Band>> {
    BANDS.with(|cell| {
        let mut cell = cell.borrow_mut();
        match &*cell {
            Some((r, b)) if *r == rate => Rc::clone(b),
            _ => {
                let b = Rc::new(bands(rate));
                *cell = Some((rate, Rc::clone(&b)));
                b
            }
        }
    })
}

/// `log1p` of the constant-Q magnitudes, `BINS` rows of `frames` values
/// (row-major), or `None` for no audio.
pub fn log_cqt(mono: &[f32], rate: u32) -> Option<(Vec<f32>, usize)> {
    if mono.is_empty() || !(MIN_RATE..=crate::analysis::MAX_RATE).contains(&rate) {
        return None;
    }
    let hop = (f64::from(rate) / FRAMES_PER_S).round() as usize;
    let frames = 1 + mono.len() / hop;
    let bands = bands_for(rate);
    let mut out = vec![0.0_f32; BINS * frames];
    for (band, row) in bands.iter().zip(out.chunks_exact_mut(frames)) {
        for (t, v) in row.iter_mut().enumerate() {
            // The filter's span in the signal, clipped to the audio (zeros outside).
            let first = (t * hop) as isize + band.start;
            let lo = (-first).max(0) as usize;
            let hi = (mono.len() as isize - first).clamp(0, band.re.len() as isize) as usize;
            if lo >= hi {
                continue;
            }
            let y = &mono[(first + lo as isize) as usize..(first + hi as isize) as usize];
            let (re, im) = dot2(y, &band.re[lo..hi], &band.im[lo..hi]);
            *v = (re.hypot(im) * band.gain).ln_1p();
        }
    }
    Some((out, frames))
}

/// Two dot products of `y` at once, in eight lanes so the compiler can
/// vectorize them.
fn dot2(y: &[f32], a: &[f32], b: &[f32]) -> (f32, f32) {
    let n = y.len().min(a.len()).min(b.len());
    let ((yc, yt), (ac, at), (bc, bt)) = (
        y[..n].as_chunks::<8>(),
        a[..n].as_chunks::<8>(),
        b[..n].as_chunks::<8>(),
    );
    let (mut sa, mut sb) = ([0.0_f32; 8], [0.0_f32; 8]);
    for ((y, a), b) in yc.iter().zip(ac).zip(bc) {
        for i in 0..8 {
            sa[i] += y[i] * a[i];
            sb[i] += y[i] * b[i];
        }
    }
    let mut ra: f32 = sa.iter().sum();
    let mut rb: f32 = sb.iter().sum();
    for ((y, a), b) in yt.iter().zip(at).zip(bt) {
        ra += y * a;
        rb += y * b;
    }
    (ra, rb)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// The chord `assets/keynet/export.py` analyzed with librosa.
    pub(crate) fn chord() -> Vec<f32> {
        let sr = 44_100.0_f64;
        (0..441_000)
            .map(|i| {
                let t = f64::from(i) / sr;
                let y: f64 = [
                    (110.0, 0.4),
                    (220.0, 0.3),
                    (261.6256, 0.25),
                    (329.6276, 0.25),
                    (440.0, 0.1),
                ]
                .iter()
                .map(|&(f, a)| a * (std::f64::consts::TAU * f * t).sin())
                .sum();
                (y * 0.5) as f32
            })
            .collect()
    }

    pub(crate) fn fixture(bytes: &[u8]) -> Vec<f32> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&b| f32::from_le_bytes(b))
            .collect()
    }

    #[test]
    fn cqt_matches_librosa() {
        let want = fixture(include_bytes!("testdata/chord_cqt.f32"));
        let (got, frames) = log_cqt(&chord(), 44_100).expect("a spectrogram");
        assert_eq!(frames, 51);
        assert_eq!(got.len(), want.len());
        let diffs: Vec<f32> = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).collect();
        let mean = diffs.iter().sum::<f32>() / diffs.len() as f32;
        let max = diffs.iter().copied().fold(0.0, f32::max);
        assert!(mean < 0.01 && max < 0.1, "mean {mean} max {max}");
    }

    #[test]
    fn odd_input() {
        assert!(log_cqt(&[], 44_100).is_none());
        assert!(log_cqt(&[0.1; 100], 0).is_none());
        for (secs, rate) in [(0.05, 44_100), (2.0, 8_000), (2.0, 96_000), (1.0, 22_050)] {
            let n = (secs * f64::from(rate)) as usize;
            let y: Vec<f32> = (0..n).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
            let (spec, frames) = log_cqt(&y, rate).expect("a spectrogram");
            assert_eq!(spec.len(), BINS * frames);
            assert!(spec.iter().all(|v| v.is_finite() && *v >= 0.0));
        }
    }
}
