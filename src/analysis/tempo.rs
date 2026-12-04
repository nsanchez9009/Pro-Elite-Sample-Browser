//! Tempo of loops (via the `bpm-key` crate) and the root note of pitched
//! one-shots.

use bpm_key::{Analysis, Config};

/// Loops are usually cut to whole bars; these are the tempos to snap to.
const SNAP_RANGE: std::ops::RangeInclusive<f32> = 70.0..=180.0;
const SNAP_TOLERANCE: f32 = 0.02;

/// Audio shorter than this is repeated before tempo detection.
const MIN_TEMPO_S: f32 = 8.0;

/// Tempo in BPM.
pub fn tempo(mono: &[f32], rate: u32) -> Option<f32> {
    if rate == 0 || rate > super::MAX_RATE {
        return None;
    }
    let cfg = Config::builder().only([Analysis::Tempo]).build().ok()?;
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
    let f = bpm_key::analyze(mono, 1, rate, &cfg).ok()?;
    f.tempo.map(|t| t.bpm).filter(|b| b.is_finite() && *b > 0.0)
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
    fn absurd_rates_have_no_tempo() {
        assert_eq!(tempo(&[0.1; 1000], u32::MAX), None);
        assert_eq!(tempo(&[0.1; 1000], 0), None);
    }

    #[test]
    fn detects_click_loop_tempo() {
        let x = synth::click_loop(120.0, 4);
        let bpm = snap_bpm(
            tempo(&x, synth::RATE).expect("a tempo"),
            x.len() as f32 / synth::RATE as f32,
        );
        assert!((bpm - 120.0).abs() <= 2.4, "{bpm}");
    }

    #[test]
    fn detects_tempo_of_short_loops() {
        // One bar: shorter than the six seconds bpm-key needs on its own.
        for bpm in [90.0, 140.0, 174.0] {
            let x = synth::click_loop(bpm, 1);
            let got = snap_bpm(
                tempo(&x, synth::RATE).expect("a tempo"),
                x.len() as f32 / synth::RATE as f32,
            );
            assert!((got - bpm).abs() <= 0.02 * bpm, "{bpm}: {got}");
        }
    }
}
