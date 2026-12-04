//! Guessing what a sample is from its file name and the folders it lives in.
//!
//! Sample packs name things fairly consistently ("Kick", "Snare", "120bpm",
//! "Am", "Loops/..."), so a keyword pass over the path gets most files right
//! without opening them. Words in the file name count more than words in the
//! folder above it, which count more than words further up.

use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;

/// What a sample is: from its name, its audio, or both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tags {
    pub kind: Kind,
    /// The category shown first; always one of `categories`.
    pub primary: Option<Category>,
    /// Every category the sample is listed under.
    pub categories: CategorySet,
    pub bpm: Option<u16>,
    pub key: Option<Key>,
    /// How sure `key` is: `NAME_SURE` when the name says it, else 0..=254.
    pub key_conf: u8,
}

/// `Tags::key_conf` of a key read from the name.
pub const NAME_SURE: u8 = 255;

/// A set of categories, one bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CategorySet(u32);

impl CategorySet {
    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn contains(self, c: Category) -> bool {
        self.0 & (1 << c as u32) != 0
    }

    pub const fn insert(&mut self, c: Category) {
        self.0 |= 1 << c as u32;
    }

    pub const fn toggle(&mut self, c: Category) {
        self.0 ^= 1 << c as u32;
    }

    pub const fn only(c: Category) -> Self {
        Self(1 << c as u32)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// In `Category::ALL` order.
    pub fn iter(self) -> impl Iterator<Item = Category> {
        Category::ALL.into_iter().filter(move |&c| self.contains(c))
    }
}

/// What a sample's path says, before any defaults: the raw evidence that
/// names contribute, for combining with what the audio says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NameTags {
    /// Categories named clearly (strong or medium words) in the file name or
    /// the folder it is in.
    pub near: CategorySet,
    /// Categories named only weakly or further up the path.
    pub far: CategorySet,
    /// The best-scoring category overall.
    pub best: Option<Category>,
    /// From loop/one-shot words only; `Unknown` when the path has none.
    pub kind: Kind,
    pub bpm: Option<u16>,
    /// Whether `bpm` was found in the file name itself.
    pub bpm_in_file: bool,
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
    /// Every category, in display order; `ALL[c as usize] == c`.
    pub const ALL: [Self; 17] = [
        Self::Kick,
        Self::Snare,
        Self::Clap,
        Self::HiHat,
        Self::Cymbal,
        Self::Tom,
        Self::Percussion,
        Self::Bass808,
        Self::Bass,
        Self::Synth,
        Self::Keys,
        Self::Pad,
        Self::Vocal,
        Self::Guitar,
        Self::Strings,
        Self::Brass,
        Self::Fx,
    ];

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
    pub const fn is_drum_hit(self) -> bool {
        matches!(self.group(), Group::Drums)
    }

    /// Stable small id, used by the index cache.
    pub const fn to_u8(self) -> u8 {
        self as u8
    }

    pub const fn from_u8(v: u8) -> Option<Self> {
        if (v as usize) < Self::ALL.len() {
            Some(Self::ALL[v as usize])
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

impl Key {
    /// The key with the same notes: A minor <-> C major. A key with no mode
    /// is its own relative.
    pub const fn relative(self) -> Self {
        match self.mode {
            Mode::Minor => Self {
                pitch: (self.pitch + 3) % 12,
                mode: Mode::Major,
            },
            Mode::Major => Self {
                pitch: (self.pitch + 9) % 12,
                mode: Mode::Minor,
            },
            Mode::Unspecified => self,
        }
    }

    /// Whether a sample in this key fits a track in `picked`: the same key or
    /// its relative. A key with no mode only says its tonic, so it fits when
    /// that pitch is the tonic of either.
    pub fn fits(self, picked: Self) -> bool {
        if picked.mode == Mode::Unspecified {
            return self.pitch == picked.pitch;
        }
        let rel = picked.relative();
        match self.mode {
            Mode::Unspecified => self.pitch == picked.pitch || self.pitch == rel.pitch,
            _ => self == picked || self == rel,
        }
    }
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

/// Tags for a path relative to its library root, from the name alone.
pub fn tags_for(rel_path: &str) -> Tags {
    names_only(&name_tags(rel_path))
}

/// Tags from name evidence alone, filling gaps with sensible defaults: a
/// stated tempo means a loop, a single drum hit means a one-shot.
pub fn names_only(n: &NameTags) -> Tags {
    let mut categories = n.near;
    if categories.is_empty()
        && let Some(best) = n.best
    {
        categories.insert(best);
    }
    let primary = match n.best {
        Some(b) if categories.contains(b) => Some(b),
        _ => categories.iter().next(),
    };
    let kind = match n.kind {
        Kind::Unknown if n.bpm.is_some() => Kind::Loop,
        Kind::Unknown if primary.is_some_and(Category::is_drum_hit) => Kind::OneShot,
        k => k,
    };
    Tags {
        kind,
        primary,
        categories,
        bpm: n.bpm,
        key: n.key,
        key_conf: if n.key.is_some() { NAME_SURE } else { 0 },
    }
}

/// What a path relative to its library root says, e.g. `Pack/Drums/Kick 01.wav`.
/// Separators must be `/`.
pub fn name_tags(rel_path: &str) -> NameTags {
    let mut comps: Vec<&str> = rel_path.split('/').filter(|c| !c.is_empty()).collect();
    let Some(file) = comps.pop() else {
        return NameTags::default();
    };
    let stem = file.rsplit_once('.').map_or(file, |(stem, _ext)| stem);

    let mut scores = [0.0_f32; 17];
    let mut near = CategorySet::empty();
    let mut loop_score = 0.0_f32;
    let mut oneshot_score = 0.0_f32;
    let mut bpm = None;
    let mut bpm_in_file = false;
    let mut key = None;

    // Walk from the file name upwards.
    let levels = std::iter::once(stem).chain(comps.iter().rev().copied());
    for (depth, comp) in levels.enumerate() {
        let weight = depth_weight(depth);
        let segments = segments(comp);

        for word in segments.iter().flat_map(|s| words(s)) {
            if let Some(&(cat, strength)) = category_words().get(word.as_str()) {
                scores[usize::from(cat.to_u8())] += weight * strength;
                if depth <= 1 && strength >= MEDIUM {
                    near.insert(cat);
                }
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
            bpm_in_file = bpm.is_some() && depth == 0;
        }
        // Keys are only trusted close to the file; pack names like "A Major Vibe"
        // would otherwise tag a whole pack.
        if key.is_none() && depth <= 1 {
            key = find_key(&segments, depth == 0);
        }
    }

    let kind = if loop_score > oneshot_score {
        Kind::Loop
    } else if oneshot_score > loop_score {
        Kind::OneShot
    } else {
        Kind::Unknown
    };

    // A bare number like "Synth_Loop_124_Am" is a tempo only on loops.
    if bpm.is_none() && kind == Kind::Loop {
        bpm = find_bare_bpm(&segments(stem));
        bpm_in_file = bpm.is_some();
    }

    let mut far = CategorySet::empty();
    for c in Category::ALL {
        if scores[c as usize] > 0.0 && !near.contains(c) {
            far.insert(c);
        }
    }

    NameTags {
        near,
        far,
        best: best_category(&scores),
        kind,
        bpm,
        bpm_in_file,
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

/// The key a name gives. In the file name itself (`is_file`), two or more
/// note or chord names ("Am D Em Bm", "Amaj7 C#m7") are a chord list, not a
/// key, so it gives none and the audio decides.
fn find_key(segments: &[&str], is_file: bool) -> Option<Key> {
    if is_file && segments.iter().filter(|s| is_note_name(s)).count() >= 2 {
        return None;
    }
    for (i, seg) in segments.iter().enumerate() {
        let next = segments.get(i + 1).copied();
        // "A minor", "Eb Min": a note followed by a mode word.
        if let (Some((pitch, rest)), Some(next)) = (parse_note(seg), next)
            && rest.is_empty()
            && let Some(mode) = key_mode(next).filter(|m| *m != Mode::Unspecified)
        {
            return Some(Key { pitch, mode });
        }
        // "F#-1": a note and its octave, i.e. one pitched note, not a key.
        let octave_follows = next.is_some_and(|n| n.len() == 1 && n.bytes().all(|b| b.is_ascii_digit()));
        if let Some(k) = parse_key_token(seg).filter(|_| !octave_follows) {
            return Some(k);
        }
    }
    None
}

/// A segment naming a note or a chord: `A`, `F#`, `Am`, `C#m7`, `Amaj7`, `Gsus4`.
fn is_note_name(seg: &str) -> bool {
    let Some((_, rest)) = parse_note(seg) else {
        return false;
    };
    if !seg.starts_with(|c: char| c.is_ascii_uppercase()) {
        return false;
    }
    let lower = rest.to_ascii_lowercase();
    let after_mode = ["major", "minor", "maj", "min", "m"]
        .iter()
        .find_map(|m| lower.strip_prefix(m))
        .unwrap_or(&lower);
    after_mode.is_empty()
        || after_mode.starts_with(|c: char| c.is_ascii_digit())
        || ["sus", "add", "dim", "aug"]
            .iter()
            .any(|q| after_mode.starts_with(q))
}

/// Like `mode_word`, but a lone capital "M" is not a mode: "FM" and "AM" are
/// synthesis and radio, not F minor and A minor.
fn key_mode(s: &str) -> Option<Mode> {
    if s == "M" { None } else { mode_word(s) }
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
    match key_mode(rest)? {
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
        assert_eq!(t.primary, Some(Category::Snare));
        assert_eq!(t.kind, Kind::OneShot);
        assert_eq!(t.bpm, None);

        let t = tags_for("Pack/One Shots/KickHard01.wav");
        assert_eq!(t.primary, Some(Category::Kick));
        assert_eq!(t.kind, Kind::OneShot);

        assert_eq!(tags_for("x/Open HiHat 3.wav").primary, Some(Category::HiHat));
    }

    #[test]
    fn file_name_beats_folder() {
        let t = tags_for("Pack/Kicks/Clap_Layer_02.wav");
        assert_eq!(t.primary, Some(Category::Clap));
    }

    #[test]
    fn specific_word_beats_machine_name() {
        assert_eq!(tags_for("TR808/TR808_Snare.wav").primary, Some(Category::Snare));
        assert_eq!(
            tags_for("Pack/808s/808_Long_C.wav").primary,
            Some(Category::Bass808)
        );
    }

    #[test]
    fn loops_with_tempo_and_key() {
        let t = tags_for("Pack/Loops/Synth_Loop_124_Am.wav");
        assert_eq!(t.kind, Kind::Loop);
        assert_eq!(t.primary, Some(Category::Synth));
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
    fn spelled_out_keys_in_capitals() {
        assert_eq!(
            tags_for("x/ICON - X PARADOX 133 CMIN.mp3").key,
            key(0, Mode::Minor)
        );
        assert_eq!(tags_for("x/Bass_Loop_35_150_Eb_Min.wav").key, key(3, Mode::Minor));
    }

    #[test]
    fn fm_and_am_are_not_keys() {
        for name in [
            "x/62_HarpsiFM_DX100_D3.wav",
            "x/AM Funk/25 AM Funk OB C#0.wav",
            "x/Tom FM Short Synare F 06.wav",
            "x/FM Bass.wav",
        ] {
            assert_eq!(tags_for(name).key, None, "{name}");
        }
    }

    #[test]
    fn chord_lists_give_no_key() {
        for name in [
            "x/Melodyloop 036 Am D Em Bm 125BPM.wav",
            "x/Melodyloop 068 Amaj7-9 C#m7-9 Emaj7 F#m7-11 G#m 124BPM.wav",
            "x/Melodyloop 039 A B F# 122BPM.wav",
        ] {
            assert_eq!(tags_for(name).key, None, "{name}");
        }
    }

    #[test]
    fn octave_numbers_are_notes_not_keys() {
        for name in [
            "x/Organ_A#-1.wav",
            "x/FunkWhiz_SH5_F#-1.wav",
            "x/OB C#0.wav",
            "x/Pad F#2.wav",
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
    fn several_categories_from_names() {
        let n = name_tags("Drums/Snare Clap 03.wav");
        assert!(n.near.contains(Category::Snare) && n.near.contains(Category::Clap));
        let t = tags_for("Drums/Snare Clap 03.wav");
        assert!(t.categories.contains(Category::Snare) && t.categories.contains(Category::Clap));
        assert_eq!(tags_for("Kicks/Kick 01.wav").primary, Some(Category::Kick));
    }

    #[test]
    fn parent_folder_is_near_higher_folders_are_far() {
        assert!(name_tags("Pack/Kicks/x.wav").near.contains(Category::Kick));
        let n = name_tags("Kick Pack/Hits/x.wav");
        assert!(n.far.contains(Category::Kick));
        assert!(!n.near.contains(Category::Kick));
        // A far category is still used when nothing nearer says anything.
        assert!(
            tags_for("Kick Pack/Hits/x.wav")
                .categories
                .contains(Category::Kick)
        );
    }

    #[test]
    fn primary_is_always_in_categories() {
        for p in [
            "Pack/Kicks/Clap_Layer_02.wav",
            "Pack/808s/808_Long_C.wav",
            "a/b/c.wav",
        ] {
            let t = tags_for(p);
            assert!(t.primary.is_none_or(|c| t.categories.contains(c)), "{p}");
            assert_eq!(t.primary.is_none(), t.categories.is_empty(), "{p}");
        }
    }

    #[test]
    fn name_kind_has_no_defaults() {
        // Defaults (drum hit => one-shot) live in names_only, not in the raw evidence.
        assert_eq!(name_tags("x/Kick 1.wav").kind, Kind::Unknown);
        assert_eq!(tags_for("x/Kick 1.wav").kind, Kind::OneShot);
        assert_eq!(name_tags("Loops/x.wav").kind, Kind::Loop);
    }

    #[test]
    fn category_set_basics() {
        let mut s = CategorySet::empty();
        assert!(s.is_empty());
        s.insert(Category::Fx);
        s.insert(Category::Kick);
        assert!(s.contains(Category::Kick) && !s.contains(Category::Snare));
        assert_eq!(s.iter().collect::<Vec<_>>(), [Category::Kick, Category::Fx]);
        let mut t = CategorySet::empty();
        t.insert(Category::Fx);
        assert!(s.intersects(t));
        assert!(!t.intersects(CategorySet::empty()));
    }

    #[test]
    fn category_ids_round_trip() {
        for v in 0..17 {
            assert_eq!(Category::from_u8(v).map(Category::to_u8), Some(v));
        }
        assert_eq!(Category::from_u8(17), None);
    }

    #[test]
    fn relative_keys() {
        let k = |pitch, mode| Key { pitch, mode };
        assert_eq!(k(9, Mode::Minor).relative(), k(0, Mode::Major));
        assert_eq!(k(0, Mode::Major).relative(), k(9, Mode::Minor));
        assert_eq!(k(6, Mode::Minor).relative(), k(9, Mode::Major));
    }

    #[test]
    fn keys_fit_their_relative() {
        let k = |pitch, mode| Key { pitch, mode };
        let a_minor = k(9, Mode::Minor);
        assert!(k(9, Mode::Minor).fits(a_minor));
        assert!(k(0, Mode::Major).fits(a_minor));
        for no in [
            k(9, Mode::Major),
            k(4, Mode::Minor),
            k(2, Mode::Minor),
            k(0, Mode::Minor),
        ] {
            assert!(!no.fits(a_minor), "{no:?}");
        }
        // No mode (a name like "Lead_G#", or a one-shot's note): its pitch is
        // the tonic of the key or of its relative.
        assert!(k(9, Mode::Unspecified).fits(a_minor));
        assert!(k(0, Mode::Unspecified).fits(a_minor));
        assert!(!k(8, Mode::Unspecified).fits(a_minor));
        // Picking a key with no mode matches that pitch only.
        let c = k(0, Mode::Unspecified);
        assert!(k(0, Mode::Major).fits(c) && k(0, Mode::Minor).fits(c) && !k(9, Mode::Minor).fits(c));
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
