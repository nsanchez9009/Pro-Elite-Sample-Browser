//! What analysis found, saved between runs so only new or changed files are
//! listened to again. Keyed by (root, relative path, size, mtime).
//!
//! File format, little-endian:
//!
//!   "CDAN" u32:format u32:ANALYSIS_VERSION
//!   u32:roots { str:path }*
//!   u32:records { u16:root u64:size u64:mtime [u8; FEATURE_COUNT]:features
//!                 u16:bpm_x10 u8:key u8:key_conf u8:note str:rel_path }*
//!   str = u32:len + UTF-8 bytes

use std::io;
use std::path::PathBuf;

use crate::analysis::classify::AudioResult;
use crate::analysis::features::{FEATURE_COUNT, Features};
use crate::library::naming::{Key, Mode};
use crate::store::binary::{Reader, invalid, put_str, put_u32};

/// Bump whenever `extract`, tempo or key detection changes what they output:
/// an old cache is then dropped and everything is analyzed again.
pub const ANALYSIS_VERSION: u32 = 4;

const MAGIC: &[u8; 4] = b"CDAN";
const FORMAT: u32 = 2;
/// "Nothing" for the one-byte key and note fields.
pub const NONE: u8 = 255;
const RECORD_MIN: usize = 2 + 8 + 8 + FEATURE_COUNT + 2 + 1 + 1 + 1 + 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub root: u16,
    pub rel_path: String,
    pub size: u64,
    pub mtime: u64,
    pub features: [u8; FEATURE_COUNT],
    /// Tempo × 10; 0 = none.
    pub bpm_x10: u16,
    /// Pitch + 12 × (0 major, 1 minor, 2 unspecified); `NONE` = none.
    pub key: u8,
    /// How sure the audio key is, 0..=254.
    pub key_conf: u8,
    /// Pitch class of a pitched one-shot; `NONE` = none.
    pub note: u8,
}

/// What analysis found about one file, in FEATURE_COUNT + 5 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packed {
    pub features: [u8; FEATURE_COUNT],
    pub bpm_x10: u16,
    pub key: u8,
    pub key_conf: u8,
    pub note: u8,
}

impl Packed {
    pub fn new(a: &AudioResult) -> Self {
        Self {
            features: quantize(&a.features),
            bpm_x10: a
                .bpm
                .map_or(0, |b| (b * 10.0).round().clamp(1.0, f32::from(u16::MAX)) as u16),
            key: a.key.map_or(NONE, |k| {
                let mode = match k.mode {
                    Mode::Major => 0,
                    Mode::Minor => 1,
                    Mode::Unspecified => 2,
                };
                k.pitch % 12 + 12 * mode
            }),
            key_conf: a.key_conf,
            note: a.note.map_or(NONE, |n| n % 12),
        }
    }

    pub fn audio(&self) -> AudioResult {
        AudioResult {
            features: dequantize(&self.features),
            bpm: (self.bpm_x10 > 0).then(|| f32::from(self.bpm_x10) / 10.0),
            key: (self.key < 36).then(|| Key {
                pitch: self.key % 12,
                mode: [Mode::Major, Mode::Minor, Mode::Unspecified][usize::from(self.key / 12)],
            }),
            key_conf: self.key_conf,
            note: (self.note < 12).then_some(self.note),
        }
    }
}

impl Record {
    pub fn from_packed((root, rel_path, size, mtime): (u16, &str, u64, u64), p: Packed) -> Self {
        Self {
            root,
            rel_path: rel_path.to_owned(),
            size,
            mtime,
            features: p.features,
            bpm_x10: p.bpm_x10,
            key: p.key,
            key_conf: p.key_conf,
            note: p.note,
        }
    }

    pub fn packed(&self) -> Packed {
        Packed {
            features: self.features,
            bpm_x10: self.bpm_x10,
            key: self.key,
            key_conf: self.key_conf,
            note: self.note,
        }
    }
}

// ---------------------------------------------------------------------------
// One byte per feature.
//
// Each field maps to 0..1 over a fixed range, then to 0..=255. Seconds, Hz,
// flux and onset counts span orders of magnitude, so those use
// ln(1 + v / unit) / ln(1 + hi / unit): even steps in ratio, about 3 % apart
// at most. Everything else is linear over lo..hi. Values outside are clamped.

#[derive(Clone, Copy)]
enum Scale {
    Linear(f32, f32),
    /// (unit, hi); lo is 0.
    Log(f32, f32),
}

const SCALES: [Scale; FEATURE_COUNT] = {
    use Scale::{Linear as L, Log};
    [
        Log(0.01, 60.0),    // duration_s
        Log(0.001, 5.0),    // attack_s
        Log(0.01, 60.0),    // decay_s
        L(0.0, 1.0),        // tail_silence
        L(-100.0, 0.0),     // rms_db
        L(-100.0, 6.0),     // peak_db
        L(0.0, 1.0),        // band < 60 Hz
        L(0.0, 1.0),        // band 60–250
        L(0.0, 1.0),        // band 250–1k
        L(0.0, 1.0),        // band 1k–5k
        L(0.0, 1.0),        // band > 5k
        Log(20.0, 22050.0), // centroid_hz
        Log(20.0, 22050.0), // rolloff_hz
        L(0.0, 1.0),        // flatness
        Log(0.01, 10.0),    // flux
        L(0.0, 1.0),        // zcr
        Log(20.0, 5000.0),  // f0_hz
        L(0.0, 1.0),        // pitch_clarity
        L(-24.0, 24.0),     // pitch_drop_st
        Log(1.0, 2000.0),   // onset_count
        Log(0.1, 50.0),     // onset_rate
        L(0.0, 1.0),        // onset_regularity
        L(0.0, 1.0),        // level_evenness
        L(0.0, 1.0),        // loop_fit
        L(-40.0, 40.0),     // mfcc 1
        L(-40.0, 40.0),
        L(-40.0, 40.0),
        L(-40.0, 40.0),
        L(-40.0, 40.0),
        L(-40.0, 40.0),
        L(-40.0, 40.0),
        L(-40.0, 40.0),
        L(-40.0, 40.0),
        L(-40.0, 40.0),
        L(-40.0, 40.0),
        L(-40.0, 40.0),
        L(-40.0, 40.0), // mfcc 13
    ]
};

/// Where `v` sits in field `i`'s range, 0..1.
fn position(i: usize, v: f32) -> f32 {
    let p = match SCALES[i] {
        Scale::Linear(lo, hi) => (v - lo) / (hi - lo),
        Scale::Log(unit, hi) => (v.max(0.0) / unit).ln_1p() / (hi / unit).ln_1p(),
    };
    if p.is_finite() { p.clamp(0.0, 1.0) } else { 0.0 }
}

fn value(i: usize, p: f32) -> f32 {
    match SCALES[i] {
        Scale::Linear(lo, hi) => lo + p * (hi - lo),
        Scale::Log(unit, hi) => unit * ((hi / unit).ln_1p() * p).exp_m1(),
    }
}

pub fn quantize(f: &Features) -> [u8; FEATURE_COUNT] {
    let a = f.to_array();
    std::array::from_fn(|i| (position(i, a[i]) * 255.0).round() as u8)
}

pub fn dequantize(q: &[u8; FEATURE_COUNT]) -> Features {
    Features::from_array(std::array::from_fn(|i| value(i, f32::from(q[i]) / 255.0)))
}

// ---------------------------------------------------------------------------
// File

pub fn encode(roots: &[PathBuf], records: &[Record]) -> Vec<u8> {
    let mut b = Vec::with_capacity(64 + records.len() * (RECORD_MIN + 48));
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&FORMAT.to_le_bytes());
    b.extend_from_slice(&ANALYSIS_VERSION.to_le_bytes());
    put_u32(&mut b, roots.len());
    for root in roots {
        put_str(&mut b, &root.to_string_lossy());
    }
    put_u32(&mut b, records.len());
    for r in records {
        b.extend_from_slice(&r.root.to_le_bytes());
        b.extend_from_slice(&r.size.to_le_bytes());
        b.extend_from_slice(&r.mtime.to_le_bytes());
        b.extend_from_slice(&r.features);
        b.extend_from_slice(&r.bpm_x10.to_le_bytes());
        b.extend_from_slice(&[r.key, r.key_conf, r.note]);
        put_str(&mut b, &r.rel_path);
    }
    b
}

/// Any problem, including an older analysis version, is an error: the
/// caller then starts from an empty cache.
pub fn decode(bytes: &[u8]) -> io::Result<(Vec<PathBuf>, Vec<Record>)> {
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC || r.u32()? != FORMAT || r.u32()? != ANALYSIS_VERSION {
        return Err(invalid("not a cratedig analysis cache, or an older version"));
    }
    let mut roots = Vec::new();
    for _ in 0..r.count(4)? {
        roots.push(PathBuf::from(r.str()?));
    }
    let n = r.count(RECORD_MIN)?;
    let mut records = Vec::with_capacity(n);
    for _ in 0..n {
        let root = u16::from_le_bytes(r.array()?);
        if usize::from(root) >= roots.len() {
            return Err(invalid("unknown root"));
        }
        let size = u64::from_le_bytes(r.array()?);
        let mtime = u64::from_le_bytes(r.array()?);
        let features = r.array()?;
        let bpm_x10 = u16::from_le_bytes(r.array()?);
        let [key, key_conf, note] = r.array()?;
        let rel_path = r.str()?.to_owned();
        records.push(Record {
            root,
            rel_path,
            size,
            mtime,
            features,
            bpm_x10,
            key,
            key_conf,
            note,
        });
    }
    if !r.0.is_empty() {
        return Err(invalid("trailing bytes"));
    }
    Ok((roots, records))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::features::{extract, synth};
    use crate::library::naming::Mode;

    fn record(i: u64) -> Record {
        Record {
            root: (i % 2) as u16,
            rel_path: format!("Pack/Drums/kick {i}.wav"),
            size: 1000 + i,
            mtime: 1_700_000_000 + i,
            features: [i as u8; FEATURE_COUNT],
            bpm_x10: if i.is_multiple_of(3) { 0 } else { 1200 + i as u16 },
            key: if i.is_multiple_of(2) { NONE } else { 9 + 12 },
            key_conf: (i * 40) as u8,
            note: NONE,
        }
    }

    fn roots() -> Vec<PathBuf> {
        vec!["/lib/one".into(), "/lib/two ü".into()]
    }

    #[test]
    fn cache_round_trip() {
        let recs: Vec<Record> = (0..5).map(record).collect();
        let (r, back) = decode(&encode(&roots(), &recs)).unwrap();
        assert_eq!(r, roots());
        assert_eq!(back, recs);
        let (r, back) = decode(&encode(&[], &[])).unwrap();
        assert!(r.is_empty() && back.is_empty());
    }

    #[test]
    fn wrong_analysis_version_is_rejected() {
        let mut bytes = encode(&roots(), &[record(1)]);
        bytes[8..12].copy_from_slice(&(ANALYSIS_VERSION + 1).to_le_bytes());
        assert!(decode(&bytes).is_err());
        let mut bytes = encode(&roots(), &[record(1)]);
        bytes[0] = b'X';
        assert!(decode(&bytes).is_err());
        // The layout before key confidence.
        let mut bytes = encode(&roots(), &[record(1)]);
        bytes[4..8].copy_from_slice(&1_u32.to_le_bytes());
        assert!(decode(&bytes).is_err());
    }

    #[test]
    fn corrupt_is_rejected() {
        let bytes = encode(&roots(), &(0..3).map(record).collect::<Vec<_>>());
        for len in 0..bytes.len() {
            assert!(decode(&bytes[..len]).is_err(), "{len}");
        }
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(decode(&extra).is_err());
    }

    #[test]
    fn damaged_files_never_panic() {
        let bytes = encode(&roots(), &(0..3).map(record).collect::<Vec<_>>());
        for i in 0..bytes.len() {
            for x in [0x01, 0x80, 0xFF] {
                let mut bad = bytes.clone();
                bad[i] ^= x;
                if let Ok((roots, records)) = decode(&bad) {
                    for r in &records {
                        assert!(usize::from(r.root) < roots.len(), "byte {i}");
                        let _ = r.packed().audio();
                    }
                }
            }
        }
    }

    #[test]
    fn quantize_round_trip_is_close() {
        for f in [
            extract(&synth::kick(), synth::RATE),
            extract(&synth::click_loop(120.0, 4), synth::RATE),
        ] {
            let q = quantize(&f);
            let d = dequantize(&q);
            assert_eq!(quantize(&d), q);
            let (a, b) = (f.to_array(), d.to_array());
            for i in 0..FEATURE_COUNT {
                let err = (position(i, a[i]) - position(i, b[i])).abs();
                assert!(err <= 0.03, "field {i}: {} vs {}", a[i], b[i]);
            }
            assert!(
                (d.f0_hz - f.f0_hz).abs() <= 0.03 * f.f0_hz.max(1.0),
                "{} {}",
                d.f0_hz,
                f.f0_hz
            );
        }
        assert_eq!(dequantize(&quantize(&Features::default())).onset_count, 0.0);
    }

    #[test]
    fn audio_round_trip() {
        let audio = AudioResult {
            features: extract(&synth::bass_808(), synth::RATE),
            bpm: Some(121.6),
            key: Some(Key {
                pitch: 9,
                mode: Mode::Minor,
            }),
            key_conf: 200,
            note: Some(9),
        };
        let r = Record::from_packed((1, "a/b.wav", 5, 6), Packed::new(&audio));
        let back = r.packed().audio();
        assert_eq!(
            (r.root, r.rel_path.as_str(), r.size, r.mtime),
            (1, "a/b.wav", 5, 6)
        );
        assert_eq!(back.bpm, Some(121.6));
        assert_eq!((back.key, back.key_conf), (audio.key, 200));
        assert_eq!(back.note, Some(9));
        let none = Packed::new(&AudioResult {
            bpm: None,
            key: None,
            key_conf: 0,
            note: None,
            ..audio
        })
        .audio();
        assert_eq!((none.bpm, none.key, none.note), (None, None, None));
    }
}
