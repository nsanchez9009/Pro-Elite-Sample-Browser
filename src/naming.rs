//! Guessing what a sample is from its file name and the folders it lives in.
//!
//! Sample packs name things fairly consistently ("Kick", "Snare", "120bpm",
//! "Am", "Loops/..."), so a keyword pass over the path gets most files right
//! without opening them. Words in the file name count more than words in the
//! folder above it, which count more than words further up.

use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;

/// What a sample sounds like, as far as the name tells us.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tags {
    pub kind: Kind,
    pub category: Option<Category>,
    /// Tempo in BPM, when the name states one.
    pub bpm: Option<u16>,
    pub key: Option<Key>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    Unknown,
    OneShot,
    Loop,
}

impl Kind {
    pub const fn label(self) -> Option<&'static str> {
        match self {
            Self::Unknown => None,
            Self::OneShot => Some("One Shot"),
            Self::Loop => Some("Loop"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Kick,
    Snare,
    Clap,
    HiHat,
    Cymbal,
    Tom,
    Percussion,
    Bass808,
    Bass,
    Synth,
    Keys,
    Pad,
    Vocal,
    Guitar,
    Strings,
    Brass,
    Fx,
}

/// The sidebar's "Library" sections. Several categories share a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Drums,
    Bass,
    Synths,
    Keys,
    Pads,
    Vocals,
    Instruments,
    Fx,
}

impl Group {
    pub const ALL: [Self; 8] = [
        Self::Drums,
        Self::Bass,
        Self::Synths,
        Self::Keys,
        Self::Pads,
        Self::Vocals,
        Self::Instruments,
        Self::Fx,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Drums => "Drums",
            Self::Bass => "Bass",
            Self::Synths => "Synths",
            Self::Keys => "Keys",
            Self::Pads => "Pads",
            Self::Vocals => "Vocals",
            Self::Instruments => "Guitar & Strings",
            Self::Fx => "FX",
        }
    }
}

impl Category {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Kick => "Kick",
            Self::Snare => "Snare",
            Self::Clap => "Clap",
            Self::HiHat => "Hihat",
            Self::Cymbal => "Cymbal",
            Self::Tom => "Tom",
            Self::Percussion => "Percussion",
            Self::Bass808 => "808",
            Self::Bass => "Bass",
            Self::Synth => "Synth",
            Self::Keys => "Keys",
            Self::Pad => "Pad",
            Self::Vocal => "Vocal",
            Self::Guitar => "Guitar",
            Self::Strings => "Strings",
            Self::Brass => "Brass",
            Self::Fx => "FX",
        }
    }

    pub const fn group(self) -> Group {
        match self {
            Self::Kick
            | Self::Snare
            | Self::Clap
            | Self::HiHat
            | Self::Cymbal
            | Self::Tom
            | Self::Percussion => Group::Drums,
            Self::Bass808 | Self::Bass => Group::Bass,
            Self::Synth => Group::Synths,
            Self::Keys => Group::Keys,
            Self::Pad => Group::Pads,
            Self::Vocal => Group::Vocals,
            Self::Guitar | Self::Strings | Self::Brass => Group::Instruments,
            Self::Fx => Group::Fx,
        }
    }

    /// Single drum hits default to one-shots when nothing else says otherwise.
    const fn is_drum_hit(self) -> bool {
        matches!(self.group(), Group::Drums)
    }

    /// Stable small id, used by the index cache.
    pub const fn to_u8(self) -> u8 {
        self as u8
    }

    pub const fn from_u8(v: u8) -> Option<Self> {
        const ALL: [Category; 17] = [
            Category::Kick,
            Category::Snare,
            Category::Clap,
            Category::HiHat,
            Category::Cymbal,
            Category::Tom,
            Category::Percussion,
            Category::Bass808,
            Category::Bass,
            Category::Synth,
            Category::Keys,
            Category::Pad,
            Category::Vocal,
            Category::Guitar,
            Category::Strings,
            Category::Brass,
            Category::Fx,
        ];
        if (v as usize) < ALL.len() {
            Some(ALL[v as usize])
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    Major,
    Minor,
    /// The name gave a root note but no major/minor.
    Unspecified,
}

/// A musical key: pitch class 0..12 (C = 0) plus mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub pitch: u8,
    pub mode: Mode,
}

const PITCH_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = PITCH_NAMES[usize::from(self.pitch % 12)];
        match self.mode {
            Mode::Major => write!(f, "{name} major"),
            Mode::Minor => write!(f, "{name} minor"),
            Mode::Unspecified => f.write_str(name),
        }
    }
}

// ---------------------------------------------------------------------------
// Keyword tables

/// How strongly a word points at a category. Specific words ("snare") beat
/// words that are often just part of a pack or machine name ("808", "sub").
const STRONG: f32 = 1.0;
const MEDIUM: f32 = 0.7;
const WEAK: f32 = 0.4;

const CATEGORY_WORDS: &[(&str, Category, f32)] = &[
    ("kick", Category::Kick, STRONG),
    ("kicks", Category::Kick, STRONG),
    ("kik", Category::Kick, STRONG),
    ("kck", Category::Kick, STRONG),
    ("bd", Category::Kick, WEAK),
    ("bassdrum", Category::Kick, STRONG),
    ("snare", Category::Snare, STRONG),
    ("snares", Category::Snare, STRONG),
    ("snr", Category::Snare, STRONG),
    ("sd", Category::Snare, WEAK),
    ("clap", Category::Clap, STRONG),
    ("claps", Category::Clap, STRONG),
    ("clp", Category::Clap, STRONG),
    ("snap", Category::Clap, MEDIUM),
    ("snaps", Category::Clap, MEDIUM),
    ("hihat", Category::HiHat, STRONG),
    ("hihats", Category::HiHat, STRONG),
    ("hat", Category::HiHat, STRONG),
    ("hats", Category::HiHat, STRONG),
    ("hh", Category::HiHat, MEDIUM),
    ("chh", Category::HiHat, MEDIUM),
    ("ohh", Category::HiHat, MEDIUM),
    ("cymbal", Category::Cymbal, STRONG),
    ("cymbals", Category::Cymbal, STRONG),
    ("crash", Category::Cymbal, STRONG),
    ("ride", Category::Cymbal, MEDIUM),
    ("splash", Category::Cymbal, MEDIUM),
    ("china", Category::Cymbal, WEAK),
    ("tom", Category::Tom, STRONG),
    ("toms", Category::Tom, STRONG),
    ("perc", Category::Percussion, STRONG),
    ("percs", Category::Percussion, STRONG),
    ("percussion", Category::Percussion, STRONG),
    ("rim", Category::Percussion, STRONG),
    ("rimshot", Category::Percussion, STRONG),
    ("shaker", Category::Percussion, STRONG),
    ("shakers", Category::Percussion, STRONG),
    ("conga", Category::Percussion, STRONG),
    ("bongo", Category::Percussion, STRONG),
    ("tamb", Category::Percussion, STRONG),
    ("tambourine", Category::Percussion, STRONG),
    ("cowbell", Category::Percussion, STRONG),
    ("clave", Category::Percussion, STRONG),
    ("woodblock", Category::Percussion, STRONG),
    ("triangle", Category::Percussion, MEDIUM),
    ("808", Category::Bass808, WEAK),
    ("808s", Category::Bass808, WEAK),
    ("bass", Category::Bass, STRONG),
    ("basses", Category::Bass, STRONG),
    ("bassline", Category::Bass, STRONG),
    ("reese", Category::Bass, STRONG),
    ("sub", Category::Bass, WEAK),
    ("synth", Category::Synth, STRONG),
    ("synths", Category::Synth, STRONG),
    ("lead", Category::Synth, STRONG),
    ("leads", Category::Synth, STRONG),
    ("stab", Category::Synth, STRONG),
    ("stabs", Category::Synth, STRONG),
    ("arp", Category::Synth, STRONG),
    ("pluck", Category::Synth, STRONG),
    ("plucks", Category::Synth, STRONG),
    ("chord", Category::Synth, WEAK),
    ("chords", Category::Synth, WEAK),
    ("piano", Category::Keys, STRONG),
    ("keys", Category::Keys, MEDIUM),
    ("rhodes", Category::Keys, STRONG),
    ("organ", Category::Keys, STRONG),
    ("epiano", Category::Keys, STRONG),
    ("wurli", Category::Keys, STRONG),
    ("pad", Category::Pad, STRONG),
    ("pads", Category::Pad, STRONG),
    ("atmos", Category::Pad, MEDIUM),
    ("atmosphere", Category::Pad, MEDIUM),
    ("drone", Category::Pad, MEDIUM),
    ("texture", Category::Pad, WEAK),
    ("vocal", Category::Vocal, STRONG),
    ("vocals", Category::Vocal, STRONG),
    ("vox", Category::Vocal, STRONG),
    ("voice", Category::Vocal, STRONG),
    ("acapella", Category::Vocal, STRONG),
    ("chant", Category::Vocal, MEDIUM),
    ("adlib", Category::Vocal, STRONG),
    ("adlibs", Category::Vocal, STRONG),
    ("guitar", Category::Guitar, STRONG),
    ("guitars", Category::Guitar, STRONG),
    ("gtr", Category::Guitar, STRONG),
    ("strings", Category::Strings, STRONG),
    ("violin", Category::Strings, STRONG),
    ("cello", Category::Strings, STRONG),
    ("brass", Category::Brass, STRONG),
    ("horn", Category::Brass, STRONG),
    ("horns", Category::Brass, STRONG),
    ("trumpet", Category::Brass, STRONG),
    ("sax", Category::Brass, STRONG),
    ("fx", Category::Fx, STRONG),
    ("sfx", Category::Fx, STRONG),
    ("riser", Category::Fx, STRONG),
    ("risers", Category::Fx, STRONG),
    ("uplifter", Category::Fx, STRONG),
    ("downlifter", Category::Fx, STRONG),
    ("sweep", Category::Fx, STRONG),
    ("impact", Category::Fx, STRONG),
    ("impacts", Category::Fx, STRONG),
    ("whoosh", Category::Fx, STRONG),
    ("transition", Category::Fx, MEDIUM),
    ("noise", Category::Fx, WEAK),
];

const LOOP_WORDS: &[&str] = &[
    "loop", "loops", "lp", "groove", "grooves", "break", "breaks", "beat", "beats",
];
const ONESHOT_WORDS: &[&str] = &["oneshot", "oneshots", "shot", "shots", "hit", "hits", "os"];

fn category_words() -> &'static HashMap<&'static str, (Category, f32)> {
    static MAP: OnceLock<HashMap<&'static str, (Category, f32)>> = OnceLock::new();
    MAP.get_or_init(|| CATEGORY_WORDS.iter().map(|&(w, c, s)| (w, (c, s))).collect())
}

// Depth weights: 0 = file name, 1 = parent folder, 2 = grandparent, ...
const DEPTH_WEIGHTS: [f32; 3] = [3.0, 2.0, 1.5];
const FAR_WEIGHT: f32 = 1.0;

fn depth_weight(depth: usize) -> f32 {
    DEPTH_WEIGHTS.get(depth).copied().unwrap_or(FAR_WEIGHT)
}

// ---------------------------------------------------------------------------
// Parsing

/// Tags for a path relative to its library root, e.g. `Pack/Drums/Kick 01.wav`.
/// Separators must be `/`.
pub fn tags_for(rel_path: &str) -> Tags {
    let mut comps: Vec<&str> = rel_path.split('/').filter(|c| !c.is_empty()).collect();
    let Some(file) = comps.pop() else {
        return Tags::default();
    };
    let stem = file.rsplit_once('.').map_or(file, |(stem, _ext)| stem);

    let mut scores = [0.0_f32; 17];
    let mut loop_score = 0.0_f32;
    let mut oneshot_score = 0.0_f32;
    let mut bpm = None;
    let mut key = None;

    // Walk from the file name upwards.
    let levels = std::iter::once(stem).chain(comps.iter().rev().copied());
    for (depth, comp) in levels.enumerate() {
        let weight = depth_weight(depth);
        let segments = segments(comp);

        for word in segments.iter().flat_map(|s| words(s)) {
            if let Some(&(cat, strength)) = category_words().get(word.as_str()) {
                scores[usize::from(cat.to_u8())] += weight * strength;
            }
            if LOOP_WORDS.contains(&word.as_str()) {
                loop_score += weight;
            }
            if ONESHOT_WORDS.contains(&word.as_str()) {
                oneshot_score += weight;
            }
        }
        // "one shot" written as two words.
        if segments
            .windows(2)
            .any(|w| eq_ic(w[0], "one") && eq_ic(w[1], "shot"))
        {
            oneshot_score += weight;
        }

        if bpm.is_none() {
            bpm = find_bpm(&segments);
        }
        // Keys are only trusted close to the file; pack names like "A Major Vibe"
        // would otherwise tag a whole pack.
        if key.is_none() && depth <= 1 {
            key = find_key(&segments);
        }
    }

    let category = best_category(&scores);
    let kind = if loop_score > oneshot_score {
        Kind::Loop
    } else if oneshot_score > loop_score {
        Kind::OneShot
    } else if bpm.is_some() {
        Kind::Loop
    } else if category.is_some_and(Category::is_drum_hit) {
        Kind::OneShot
    } else {
        Kind::Unknown
    };

    // A bare number like "Synth_Loop_124_Am" is a tempo only on loops.
    if bpm.is_none() && kind == Kind::Loop {
        bpm = find_bare_bpm(&segments(stem));
    }

    Tags {
        kind,
        category,
        bpm,
        key,
    }
}

fn best_category(scores: &[f32; 17]) -> Option<Category> {
    // Ties go to the earlier (more specific) category, matching table order.
    let (idx, &best) = scores
        .iter()
        .enumerate()
        .fold((0, &0.0_f32), |acc, cur| if cur.1 > acc.1 { cur } else { acc });
    if best > 0.0 {
        Category::from_u8(u8::try_from(idx).ok()?)
    } else {
        None
    }
}

/// Splits a path component on separators: spaces, `_`, `-`, `.`, brackets.
fn segments(comp: &str) -> Vec<&str> {
    comp.split(|c: char| c.is_whitespace() || "_-.,()[]{}+&".contains(c))
        .filter(|s| !s.is_empty())
        .collect()
}

/// Lowercase words inside a segment, also split at camelCase and letter/digit
/// boundaries: `KickHard01` -> `kick`, `hard`, `01`; `HiHat` -> `hi`, `hat`, and
/// the joined `hihat`.
fn words(segment: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut prev: Option<char> = None;
    for c in segment.chars() {
        if !c.is_alphanumeric() {
            flush(&mut out, &mut cur);
            prev = None;
            continue;
        }
        if let Some(p) = prev {
            let boundary = (p.is_lowercase() && c.is_uppercase())
                || (p.is_alphabetic() && c.is_ascii_digit())
                || (p.is_ascii_digit() && c.is_alphabetic());
            if boundary {
                flush(&mut out, &mut cur);
            }
        }
        cur.extend(c.to_lowercase());
        prev = Some(c);
    }
    flush(&mut out, &mut cur);

    // The whole segment lowercased too, so "HiHat" also matches "hihat".
    if out.len() > 1 {
        let joined: String = segment
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        out.push(joined);
    }
    out
}

fn flush(out: &mut Vec<String>, cur: &mut String) {
    if !cur.is_empty() {
        out.push(std::mem::take(cur));
    }
}

fn eq_ic(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

const BPM_RANGE: std::ops::RangeInclusive<u16> = 50..=250;
const BARE_BPM_RANGE: std::ops::RangeInclusive<u16> = 60..=200;

/// "120bpm", "bpm120", "120 BPM", "120_bpm".
fn find_bpm(segments: &[&str]) -> Option<u16> {
    for (i, seg) in segments.iter().enumerate() {
        let lower = seg.to_ascii_lowercase();
        let digits = if let Some(n) = lower.strip_suffix("bpm") {
            n
        } else if let Some(n) = lower.strip_prefix("bpm") {
            n
        } else if segments.get(i + 1).is_some_and(|next| eq_ic(next, "bpm")) {
            lower.as_str()
        } else {
            continue;
        };
        if let Some(v) = parse_number(digits).filter(|v| BPM_RANGE.contains(v)) {
            return Some(v);
        }
    }
    None
}

/// A number standing alone as a segment, e.g. the "124" in "Synth_Loop_124_Am".
fn find_bare_bpm(segments: &[&str]) -> Option<u16> {
    segments
        .iter()
        .filter_map(|s| parse_number(s))
        .find(|v| BARE_BPM_RANGE.contains(v))
}

/// Whole numbers only; "120.5" was already split at the dot, which is fine.
fn parse_number(s: &str) -> Option<u16> {
    if s.is_empty() || s.len() > 3 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn find_key(segments: &[&str]) -> Option<Key> {
    for (i, seg) in segments.iter().enumerate() {
        if let Some(k) = parse_key_token(seg) {
            return Some(k);
        }
        // "A minor", "F# Maj": a bare note followed by a mode word.
        if let (Some((pitch, rest)), Some(next)) = (parse_note(seg), segments.get(i + 1))
            && rest.is_empty()
            && let Some(mode) = mode_word(next).filter(|m| *m != Mode::Unspecified)
        {
            return Some(Key { pitch, mode });
        }
    }
    None
}

/// One token that is a whole key: `Am`, `C#m`, `Bbmin`, `F#maj`, `Ebminor`, `G#`.
///
/// To avoid reading ordinary words as keys, the note letter must be uppercase
/// unless the token spells out the mode (`amin`, `cmajor`), and a bare note
/// with no mode needs an accidental (`C#`, not `C`).
fn parse_key_token(tok: &str) -> Option<Key> {
    let (pitch, rest) = parse_note(tok)?;
    let upper = tok.starts_with(|c: char| c.is_ascii_uppercase());
    let has_accidental = tok.len() - rest.len() > 1;
    match mode_word(rest)? {
        Mode::Unspecified if rest.is_empty() => (has_accidental && upper).then_some(Key {
            pitch,
            mode: Mode::Unspecified,
        }),
        Mode::Unspecified => None,
        mode => {
            let spelled_out = rest.len() > 1;
            (upper || spelled_out).then_some(Key { pitch, mode })
        }
    }
}

/// Parses a note name at the start of `tok`: letter + optional `#`/`b`.
/// Returns the pitch class and the remainder.
fn parse_note(tok: &str) -> Option<(u8, &str)> {
    let mut chars = tok.chars();
    let base: u8 = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = chars.as_str();
    // "Bbm" = B flat minor, but "Bm" = B minor: a 'b' is a flat only when
    // what follows is still a valid mode (or nothing).
    if let Some(r) = rest.strip_prefix('#') {
        return Some(((base + 1) % 12, r));
    }
    if let Some(r) = rest.strip_prefix('b')
        && mode_word(r).is_some()
    {
        return Some(((base + 11) % 12, r));
    }
    Some((base, rest))
}

fn mode_word(s: &str) -> Option<Mode> {
    match s.to_ascii_lowercase().as_str() {
        "" => Some(Mode::Unspecified),
        "m" | "min" | "minor" => Some(Mode::Minor),
        "maj" | "major" => Some(Mode::Major),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(pitch: u8, mode: Mode) -> Option<Key> {
        Some(Key { pitch, mode })
    }

    #[test]
    fn drum_one_shots() {
        let t = tags_for("Pack/Drums/Snares/MICK_SNARE_shocked.wav");
        assert_eq!(t.category, Some(Category::Snare));
        assert_eq!(t.kind, Kind::OneShot);
        assert_eq!(t.bpm, None);

        let t = tags_for("Pack/One Shots/KickHard01.wav");
        assert_eq!(t.category, Some(Category::Kick));
        assert_eq!(t.kind, Kind::OneShot);

        assert_eq!(tags_for("x/Open HiHat 3.wav").category, Some(Category::HiHat));
    }

    #[test]
    fn file_name_beats_folder() {
        let t = tags_for("Pack/Kicks/Clap_Layer_02.wav");
        assert_eq!(t.category, Some(Category::Clap));
    }

    #[test]
    fn specific_word_beats_machine_name() {
        assert_eq!(tags_for("TR808/TR808_Snare.wav").category, Some(Category::Snare));
        assert_eq!(
            tags_for("Pack/808s/808_Long_C.wav").category,
            Some(Category::Bass808)
        );
    }

    #[test]
    fn loops_with_tempo_and_key() {
        let t = tags_for("Pack/Loops/Synth_Loop_124_Am.wav");
        assert_eq!(t.kind, Kind::Loop);
        assert_eq!(t.category, Some(Category::Synth));
        assert_eq!(t.bpm, Some(124));
        assert_eq!(t.key, key(9, Mode::Minor));

        let t = tags_for("Pack/Drum Loops/Electro Groove 128bpm.wav");
        assert_eq!(t.kind, Kind::Loop);
        assert_eq!(t.bpm, Some(128));

        assert_eq!(tags_for("x/bass_120_BPM_F#min.wav").bpm, Some(120));
        assert_eq!(tags_for("x/bass_120_BPM_F#min.wav").key, key(6, Mode::Minor));
    }

    #[test]
    fn bare_numbers_are_not_tempos_on_one_shots() {
        let t = tags_for("Pack/Kicks/Kick 120.wav");
        assert_eq!(t.kind, Kind::OneShot);
        assert_eq!(t.bpm, None);
    }

    #[test]
    fn keys() {
        assert_eq!(tags_for("x/Pad_C#m.wav").key, key(1, Mode::Minor));
        assert_eq!(tags_for("x/Pad_Bbm.wav").key, key(10, Mode::Minor));
        assert_eq!(tags_for("x/Pad_Bm.wav").key, key(11, Mode::Minor));
        assert_eq!(tags_for("x/Pad_Ebmaj.wav").key, key(3, Mode::Major));
        assert_eq!(tags_for("x/chords cminor.wav").key, key(0, Mode::Minor));
        assert_eq!(tags_for("x/Keys A minor.wav").key, key(9, Mode::Minor));
        assert_eq!(tags_for("x/Lead_G#.wav").key, key(8, Mode::Unspecified));
    }

    #[test]
    fn ordinary_words_are_not_keys() {
        for name in [
            "x/i am here.wav",
            "x/Bass.wav",
            "x/Deep Ambience.wav",
            "x/Kick_C.wav",
            "x/Dmx Kit.wav",
        ] {
            assert_eq!(tags_for(name).key, None, "{name}");
        }
    }

    #[test]
    fn keys_in_pack_names_are_ignored() {
        assert_eq!(tags_for("Am Vibes Pack/Drums/Kicks/kick.wav").key, None);
    }

    #[test]
    fn nothing_to_go_on() {
        assert_eq!(tags_for("weird/thing.wav"), Tags::default());
        assert_eq!(tags_for(""), Tags::default());
    }

    #[test]
    fn category_ids_round_trip() {
        for v in 0..17 {
            assert_eq!(Category::from_u8(v).map(Category::to_u8), Some(v));
        }
        assert_eq!(Category::from_u8(17), None);
    }

    #[test]
    fn key_display() {
        assert_eq!(
            Key {
                pitch: 6,
                mode: Mode::Minor
            }
            .to_string(),
            "F# minor"
        );
        assert_eq!(
            Key {
                pitch: 0,
                mode: Mode::Unspecified
            }
            .to_string(),
            "C"
        );
    }
}
