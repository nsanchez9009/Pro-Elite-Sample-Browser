//! Tempo and key of loops (via the `bpm-key` crate) and the root note of
//! pitched one-shots.

use bpm_key::{Analysis, Config};

use crate::library::naming::{Key, Mode};

/// Keys whose lead over the runner-up is smaller than this are guesses.
pub const KEY_MIN_MARGIN: f32 = 0.15;

/// Loops are usually cut to whole bars; these are the tempos to snap to.
const SNAP_RANGE: std::ops::RangeInclusive<f32> = 70.0..=180.0;
const SNAP_TOLERANCE: f32 = 0.02;

/// Audio shorter than this is repeated before tempo detection.
const MIN_TEMPO_S: f32 = 8.0;

/// Tempo in BPM, and key with its margin of confidence.
pub fn tempo_and_key(mono: &[f32], rate: u32) -> (Option<f32>, Option<(Key, f32)>) {
    let Ok(cfg) = Config::builder().only([Analysis::Tempo, Analysis::Key]).build() else {
        return (None, None);
    };
    // bpm-key needs about six seconds; a loop repeats seamlessly, so play it
    // a few times over, as a DAW would.
    let tiled: Vec<f32>;
    let mono = if !mono.is_empty() && (mono.len() as f32) < MIN_TEMPO_S * rate as f32 {
        let reps = (MIN_TEMPO_S * rate as f32 / mono.len() as f32).ceil() as usize;
        tiled = mono.repeat(reps);
        &tiled[..]
    } else {
        mono
    };
    let Ok(f) = bpm_key::analyze(mono, 1, rate, &cfg) else {
        return (None, None);
    };
    let bpm = f.tempo.map(|t| t.bpm).filter(|b| b.is_finite() && *b > 0.0);
    let key = f.key.map(|k| {
        let mode = match k.key.mode {
            bpm_key::Mode::Major => Mode::Major,
            bpm_key::Mode::Minor => Mode::Minor,
        };
        (
            Key {
                pitch: k.key.tonic.index(),
                mode,
            },
            k.margin,
        )
    });
    (bpm, key)
}

/// `detected` moved to the nearest tempo at which the clip is a whole number
/// of 4/4 bars (1–32), if one is within 2 % of it, its double or its half.
pub fn snap_bpm(detected: f32, duration_s: f32) -> f32 {
    if !(detected > 0.0 && duration_s > 0.0) {
        return detected;
    }
    let candidates: Vec<f32> = (1..=32)
        .map(|bars| bars as f32 * 4.0 * 60.0 / duration_s)
        .filter(|b| SNAP_RANGE.contains(b))
        .collect();
    for target in [detected, detected * 2.0, detected / 2.0] {
        let best = candidates
            .iter()
            .copied()
            .min_by(|a, b| (a - target).abs().total_cmp(&(b - target).abs()));
        if let Some(c) = best
            && (c - target).abs() <= SNAP_TOLERANCE * target
        {
            return c;
        }
    }
    detected
}

/// Nearest pitch class (C = 0) of a frequency, A4 = 440 Hz.
pub fn note_from_f0(f0_hz: f32) -> Option<u8> {
    if !(20.0..=5000.0).contains(&f0_hz) {
        return None;
    }
    let midi = 69.0 + 12.0 * (f0_hz / 440.0).log2();
    Some((midi.round() as i32).rem_euclid(12) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::features::synth;

    #[test]
    fn snap_to_bars() {
        assert_eq!(snap_bpm(119.0, 8.0), 120.0);
        assert_eq!(snap_bpm(60.0, 8.0), 120.0);
        assert_eq!(snap_bpm(133.0, 8.0), 133.0);
        assert_eq!(snap_bpm(0.0, 0.0), 0.0);
    }

    #[test]
    fn note_names() {
        assert_eq!(note_from_f0(55.0), Some(9));
        assert_eq!(note_from_f0(261.6), Some(0));
        assert_eq!(note_from_f0(0.0), None);
        assert_eq!(note_from_f0(f32::NAN), None);
    }

    #[test]
    fn detects_click_loop_tempo() {
        let x = synth::click_loop(120.0, 4);
        let (bpm, _) = tempo_and_key(&x, synth::RATE);
        let bpm = snap_bpm(bpm.expect("a tempo"), x.len() as f32 / synth::RATE as f32);
        assert!((bpm - 120.0).abs() <= 2.4, "{bpm}");
    }

    #[test]
    fn detects_tempo_of_short_loops() {
        // One bar: shorter than the six seconds bpm-key needs on its own.
        for bpm in [90.0, 140.0, 174.0] {
            let x = synth::click_loop(bpm, 1);
            let (got, _) = tempo_and_key(&x, synth::RATE);
            let got = snap_bpm(got.expect("a tempo"), x.len() as f32 / synth::RATE as f32);
            assert!((got - bpm).abs() <= 0.02 * bpm, "{bpm}: {got}");
        }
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
                let margin = tempo_and_key(&pattern(bpm, bars), synth::RATE)
                    .1
                    .map_or(0.0, |k| k.1);
                assert!(margin < KEY_MIN_MARGIN, "{bpm} BPM, {bars} bars: {margin}");
            }
        }
        for chord in [[220.0_f32, 261.63, 329.63], [261.63, 329.63, 392.0]] {
            let x: Vec<f32> = (0..(4.0 * r) as usize)
                .map(|i| {
                    let t = i as f32 / r;
                    let tone: f32 = chord.iter().map(|f| (std::f32::consts::TAU * f * t).sin()).sum();
                    0.25 * (-(t % 0.5) / 0.2).exp() * tone
                })
                .collect();
            let margin = tempo_and_key(&x, synth::RATE).1.expect("a key").1;
            assert!(margin >= KEY_MIN_MARGIN, "{chord:?}: {margin}");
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
        let (_, key) = tempo_and_key(&x, synth::RATE);
        let (key, margin) = key.expect("a key");
        assert!(key.pitch == 9 || key.pitch == 0, "{key:?} {margin}");
        assert!(tempo_and_key(&[], synth::RATE).1.is_none());
    }
}
