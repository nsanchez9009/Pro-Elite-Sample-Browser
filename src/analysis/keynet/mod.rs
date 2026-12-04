//! Musical key from audio with KeyNet, the convolutional network of
//! F. Korzeniowski and G. Widmer ("Genre-Agnostic Key Classification with
//! Convolutional Neural Networks", ISMIR 2018), trained by A. Sommer
//! (github.com/a1ex90/MusicalKeyCNN, MIT; see assets/keynet/LICENSE).

mod cqt;

use std::sync::OnceLock;

use crate::library::naming::{Key, Mode};

/// The trained weights: conv1..conv9 with batch norm folded in, each as
/// weights [out][in][k][k] then bias [out], f32 little-endian.
const WEIGHTS: &[u8] = include_bytes!("../../../assets/keynet/keynet.bin");
/// (in channels, out channels, kernel size) of each layer.
const LAYERS: [(usize, usize, usize); 9] = [
    (1, 20, 5),
    (20, 20, 3),
    (20, 40, 3),
    (40, 40, 3),
    (40, 80, 3),
    (80, 80, 3),
    (80, 160, 3),
    (160, 160, 3),
    (160, 24, 1),
];
/// After which layers (0-based) a 2x2 max pool follows.
const POOL_AFTER: [usize; 3] = [1, 3, 5];

const fn param_count() -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < LAYERS.len() {
        let (cin, cout, k) = LAYERS[i];
        n += cout * cin * k * k + cout;
        i += 1;
    }
    n
}
const _: () = assert!(
    WEIGHTS.len() == param_count() * 4,
    "keynet.bin doesn't fit the layers"
);

/// Output classes 0..12 are minor keys, 12..24 major, on these tonics.
const MINOR_TONICS: [u8; 12] = [8, 3, 10, 5, 0, 7, 2, 9, 4, 11, 6, 1];
const MAJOR_TONICS: [u8; 12] = [11, 6, 1, 8, 3, 10, 5, 0, 7, 2, 9, 4];

/// Audio shorter than this is repeated first, as a DAW loops it.
const MIN_SECONDS: usize = 16;
/// Audio keys less sure than this are guesses and are dropped.
pub const KEY_MIN_CONF: f32 = 0.2;
/// The network's pools need at least this many frames.
const MIN_FRAMES: usize = 8;

struct Layer {
    cin: usize,
    cout: usize,
    k: usize,
    weights: Vec<f32>,
    bias: Vec<f32>,
}

fn layers() -> &'static [Layer] {
    static LAYERS_: OnceLock<Vec<Layer>> = OnceLock::new();
    LAYERS_.get_or_init(|| {
        let mut floats = WEIGHTS.as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b));
        LAYERS
            .iter()
            .map(|&(cin, cout, k)| Layer {
                cin,
                cout,
                k,
                weights: floats.by_ref().take(cout * cin * k * k).collect(),
                bias: floats.by_ref().take(cout).collect(),
            })
            .collect()
    })
}

/// The key of a loop and the network's confidence in it (0..1), or `None`
/// for no audio.
pub fn key(mono: &[f32], rate: u32) -> Option<(Key, f32)> {
    if mono.is_empty() || rate == 0 || rate > super::MAX_RATE {
        return None;
    }
    let need = MIN_SECONDS * rate as usize;
    let tiled;
    let mono = if mono.len() < need {
        tiled = mono.repeat(need.div_ceil(mono.len()));
        &tiled[..]
    } else {
        mono
    };
    let (spec, frames) = cqt::log_cqt(mono, rate)?;
    let logits = logits(&spec, frames)?;
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let exp: Vec<f32> = logits.iter().map(|l| (l - max).exp()).collect();
    let sum: f32 = exp.iter().sum();
    let (best, &e) = exp.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let key = if best < 12 {
        Key {
            pitch: MINOR_TONICS[best],
            mode: Mode::Minor,
        }
    } else {
        Key {
            pitch: MAJOR_TONICS[best - 12],
            mode: Mode::Major,
        }
    };
    Some((key, e / sum))
}

/// The network's 24 outputs for a spectrogram of `frames` columns; like the
/// reference, the last two frames are left out.
fn logits(spec: &[f32], frames: usize) -> Option<Vec<f32>> {
    let w = frames.checked_sub(2).filter(|&w| w >= MIN_FRAMES)?;
    let mut x = Tensor {
        c: 1,
        h: cqt::BINS,
        w,
        data: Vec::with_capacity(cqt::BINS * w),
    };
    for row in spec.chunks_exact(frames) {
        x.data.extend_from_slice(&row[..w]);
    }
    for (i, layer) in layers().iter().enumerate() {
        x = conv_elu(&x, layer);
        if POOL_AFTER.contains(&i) {
            x = max_pool(&x);
        }
    }
    let plane = x.h * x.w;
    Some(
        x.data
            .chunks_exact(plane)
            .map(|p| p.iter().sum::<f32>() / plane as f32)
            .collect(),
    )
}

/// Channels x height x width, row-major.
struct Tensor {
    c: usize,
    h: usize,
    w: usize,
    data: Vec<f32>,
}

/// Convolution with "same" zero padding, plus bias, then ELU.
fn conv_elu(x: &Tensor, l: &Layer) -> Tensor {
    debug_assert_eq!(x.c, l.cin);
    let (h, w, k) = (x.h, x.w, l.k);
    let pad = k / 2;
    let plane = h * w;
    let mut out = vec![0.0_f32; l.cout * plane];
    for (o, out_plane) in out.chunks_exact_mut(plane).enumerate() {
        out_plane.fill(l.bias[o]);
        for i in 0..l.cin {
            let input = &x.data[i * plane..(i + 1) * plane];
            let kernel = &l.weights[(o * l.cin + i) * k * k..(o * l.cin + i + 1) * k * k];
            for dy in 0..k {
                for dx in 0..k {
                    let wgt = kernel[dy * k + dx];
                    // Output column x reads input column x + dx - pad.
                    let x0 = pad.saturating_sub(dx);
                    let x1 = (w + pad).saturating_sub(dx).min(w);
                    if x0 >= x1 {
                        continue;
                    }
                    for y in 0..h {
                        let sy = y + dy;
                        if sy < pad || sy - pad >= h {
                            continue;
                        }
                        let src = &input[(sy - pad) * w..(sy - pad + 1) * w];
                        let dst = &mut out_plane[y * w..(y + 1) * w];
                        let shift = x0 + dx - pad;
                        for (d, s) in dst[x0..x1].iter_mut().zip(&src[shift..shift + (x1 - x0)]) {
                            *d += wgt * s;
                        }
                    }
                }
            }
        }
        for v in out_plane.iter_mut() {
            if *v < 0.0 {
                *v = v.exp_m1();
            }
        }
    }
    Tensor {
        c: l.cout,
        h,
        w,
        data: out,
    }
}

/// 2x2 max pool, dropping an odd last row or column.
fn max_pool(x: &Tensor) -> Tensor {
    let (h, w) = (x.h / 2, x.w / 2);
    let mut data = Vec::with_capacity(x.c * h * w);
    for plane in x.data.chunks_exact(x.h * x.w) {
        for y in 0..h {
            for xx in 0..w {
                let at = |r: usize, c: usize| plane[r * x.w + c];
                data.push(
                    at(2 * y, 2 * xx)
                        .max(at(2 * y, 2 * xx + 1))
                        .max(at(2 * y + 1, 2 * xx))
                        .max(at(2 * y + 1, 2 * xx + 1)),
                );
            }
        }
    }
    Tensor { c: x.c, h, w, data }
}

#[cfg(test)]
mod tests {
    use super::cqt::tests::{chord, fixture};
    use super::*;
    use crate::analysis::features::synth;

    #[test]
    fn logits_match_torch() {
        let spec = fixture(include_bytes!("testdata/chord_cqt.f32"));
        let want = fixture(include_bytes!("testdata/chord_logits.f32"));
        let got = logits(&spec, 51).expect("logits");
        for (g, w) in got.iter().zip(&want) {
            assert!((g - w).abs() < 1e-3, "{got:?}\n{want:?}");
        }
    }

    #[test]
    fn a_minor_chord() {
        let (k, conf) = key(&chord(), 44_100).expect("a key");
        assert_eq!((k.pitch, k.mode), (9, Mode::Minor), "{k:?}");
        assert!(conf > 0.3 && conf <= 1.0, "{conf}");
    }

    #[test]
    fn too_narrow_or_empty_is_none() {
        assert!(logits(&vec![0.5; cqt::BINS * 9], 9).is_none());
        assert!(key(&[], 44_100).is_none());
        // A damaged file's absurd rate must not ask for gigabytes.
        assert!(key(&[0.1; 1000], u32::MAX).is_none());
        // Very short audio is repeated, so it still gets an answer.
        assert!(key(&[0.2; 2_000], 44_100).is_some());
    }

    #[test]
    fn drum_loops_have_no_clear_key_but_chords_do() {
        let r = synth::RATE as f32;
        let pattern = |bpm: f32, bars: usize| {
            let step = 60.0 / bpm / 4.0;
            let mut out = vec![0.0_f32; (step * 16.0 * bars as f32 * r) as usize];
            let len = out.len();
            let mut put = |hit: &[f32], s: usize| {
                let start = ((s as f32 * step * r) as usize).min(len);
                for (o, h) in out[start..].iter_mut().zip(hit) {
                    *o += h;
                }
            };
            for bar in 0..bars {
                for s in (0..16).step_by(2) {
                    put(&synth::hat(), bar * 16 + s);
                }
                put(&synth::kick(), bar * 16);
                put(&synth::kick(), bar * 16 + 8);
            }
            out
        };
        for bpm in [90.0, 120.0, 140.0, 170.0] {
            for bars in [1, 2, 4] {
                let conf = key(&pattern(bpm, bars), synth::RATE).map_or(0.0, |k| k.1);
                assert!(conf < KEY_MIN_CONF, "{bpm} BPM, {bars} bars: {conf}");
            }
        }
        // Plucked triads over their root, with overtones like a real instrument.
        for (want, chord) in [
            (9, [110.0_f32, 220.0, 261.63, 329.63]),
            (0, [130.81, 261.63, 329.63, 392.0]),
        ] {
            let x: Vec<f32> = (0..(4.0 * r) as usize)
                .map(|i| {
                    let t = i as f32 / r;
                    let tone: f32 = chord
                        .iter()
                        .flat_map(|f| {
                            (1..=4).map(move |h| (std::f32::consts::TAU * f * h as f32 * t).sin() / h as f32)
                        })
                        .sum();
                    0.15 * (-(t % 0.5) / 0.2).exp() * tone
                })
                .collect();
            let (k, conf) = key(&x, synth::RATE).expect("a key");
            assert!(k.pitch == want || k.relative().pitch == want, "{chord:?}: {k:?}");
            assert!(conf >= KEY_MIN_CONF, "{chord:?}: {conf}");
        }
    }

    #[test]
    fn detects_a_minor_chord_loop() {
        let rate = synth::RATE as f32;
        let beat = 0.5;
        let x: Vec<f32> = (0..(8.0 * rate) as usize)
            .map(|i| {
                let t = i as f32 / rate;
                let env = (-(t % beat) / 0.2).exp();
                let chord: f32 = [220.0_f32, 261.63, 329.63]
                    .iter()
                    .map(|f| (std::f32::consts::TAU * f * t).sin())
                    .sum();
                0.25 * env * chord
            })
            .collect();
        let (k, conf) = key(&x, synth::RATE).expect("a key");
        assert!(k.pitch == 9 || k.pitch == 0, "{k:?} {conf}");
        assert!(conf >= KEY_MIN_CONF, "{conf}");
    }
}
