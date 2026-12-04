# Audio analysis and Settings: design

Status: draft for the owner's approval, 2026-12-03.

## Intent

cratedig is an open-source, lightweight sample browser for anyone who makes
music, on macOS, Windows and Linux. Today every tag (kind, category, BPM, key)
is guessed from file and folder names (`src/naming.rs`), so badly named samples
land in the wrong place or nowhere. The owner's vision: you start the app, it
listens to the samples in your Places, and everything ends up in its spot. The
first run may take a while; after that it is instant.

Alongside it: a sample can carry several category tags, a dice button
shuffles the list, and a Settings tab with audio output options.

## Goals

- Analyze every sample's audio in the background, fully offline, and use it to
  set: one-shot vs loop, category (Kick, Snare, … FX), BPM for loops, key for
  tonal loops, and the root note of tonal one-shots (808s, bass, synth hits).
- Works well for any user, including one with a small or badly named library.
- Gets better for users with large, well-named libraries by learning from their
  own clearly named samples.
- First run on ~155k files finishes in roughly the time it takes to read the
  library once; the app stays usable throughout and shows progress.
- Results are cached; later starts only analyze new or changed files.
- **Several tags per sample** (owner's request: "so you never don't find a
  sample"). A sample is listed under every category the name or the audio
  supports, e.g. a "Snare Clap" or a snare the audio hears as a clap shows up
  under both.
- **Dice button** next to the tag chips (owner's request): shuffles the list
  so you keep finding something unexpected in your collection.
- Settings: choose the audio output device; turn analysis on or off; redo it.

## Non-goals

- "Find similar" (later; the stored features make it possible).
- Editing or overriding a sample's tags by hand.
- Several *kinds*: a sample is a loop or a one-shot (or unknown), never both.
- Beat grids, slicing, waveform zoom.
- Dragging into DAWs on Linux (separate task).

## Anti-goals (failure even if it works)

- Any network access, AI service, API, account, or downloaded model.
- Neural networks or bundled pretrained models (the owner ruled out "AI"; also
  heavy and hard to build for contributors).
- C/C++ dependencies or anything that makes `cargo build` harder on Windows or
  Linux.
- Noticeable cost when idle: no polling, no repaint loop, 0% CPU once analysis
  is done.
- Hogging the machine during analysis so the user can't make music meanwhile.
- Tuning the rules so they only fit the owner's library.

## Constraints

- Rust + egui 0.38 (eframe, glow), as now. Zero clippy warnings, `cargo fmt`.
- Pure-Rust, permissively licensed (MIT/Apache) dependencies only, since cratedig
  is MIT.
- Index memory today is ~19 MB for 155k files; analysis should add well under
  that again.
- Nothing heavy on the UI thread.

## Approaches considered

1. **Hand-written rules only.** Measure each sound, decide with thresholds.
   Same for everyone, predictable, but weak on in-between sounds (808 vs bass,
   perc vs snare, FX vs synth).
2. **Learn only from the user's own named samples.** Accurate with big,
   well-named libraries; useless for a new user with a messy one.
3. **Both (chosen).** Built-in rules work for everyone from the first launch;
   where a library has enough clearly named examples of a category, a small
   statistical model learned from them sharpens the result. Plain math in the
   app, no model files.

Also looked at and rejected: Essentia (C++, AGPL, its classifiers are TensorFlow
models with non-commercial licenses), on-device neural nets like YAMNet (AI,
tens of MB, not trained on producer one-shots).

**For BPM and key** we use the [`bpm-key`](https://docs.rs/bpm-key) crate
(pure Rust, MIT/Apache, no ML, deps: `realfft`, `ebur128`) with
`default-features = false`, feeding it audio we have already decoded, so it adds
no second decoder. Chosen by Claude, with the owner's go-ahead ("whatever you
think is best").

## Design

### Pipeline

For each sample, a worker thread:

1. Decodes with the existing symphonia path (`audio::decode`), but only the
   first 30 s, mixed to mono. Short files (most samples) are read whole.
2. Computes a fixed **feature vector** (~24 numbers) describing the sound:
   - length; attack time; decay time to -40 dB; how much of the file is
     silent at the end;
   - energy in bands: sub (<60 Hz), low (60–250), low-mid, mid, high (>5 kHz);
   - spectral centroid, rolloff, flatness (noisy vs tonal), flux;
   - zero-crossing rate;
   - pitch: f0 and how clearly pitched (YIN), and whether the pitch glides down
     (kicks/808s);
   - onsets: count, rate, regularity, how even the loudness stays over time.
   Features are computed on short frames (FFT via `realfft`, already pulled in
   by `bpm-key`) and summarized (mean, and for a few the spread over time).
3. For loop candidates only, runs `bpm-key` (tempo + key). For tonal one-shots,
   the YIN f0 gives a root note.
4. Sends features + BPM/key/note back to the UI thread in batches.

### Classifier

Classification runs on stored features, not audio, so improving the
classifier never needs a re-decode.

**Kind (one-shot vs loop).** Rules: a loop is long enough, has several onsets,
does not decay into silence, and its length fits a whole number of beats at a
plausible tempo (70–180 BPM). One-shots are short or have one main onset and a
decaying tail.

**Category, layer 1: built-in rules.** Rules score the categories that sound
alone can tell apart reliably: Kick, Snare, Clap, HiHat, Cymbal, Tom,
Percussion, 808, Bass, FX, and where feasible Pad and Vocal (e.g. kick: short,
strong sub/low energy, pitch gliding down, fast attack; hihat: short, almost
all energy above 5 kHz, noisy; 808: long tonal low-end with a clear f0). For
the instrument categories (Synth, Keys, Guitar, Strings, Brass) layer 1
abstains; only names or the learned layer assign them. Scores double as a
confidence, and layer 1 abstains whenever it is unsure. *(Claude's call: rules
for timbres hand-written features can't separate would never be done.)*

**Category, layer 2: learned from the library.** After a batch of analysis,
take samples whose *file name* contains a strong category word (e.g. "Kick" in
the name, not just a folder) as examples. For each category with at least ~40
examples, fit a diagonal Gaussian over standardized features (mean + variance
per feature). Classify a sample by combining layer 1 scores with the Gaussian
likelihoods of the categories that have a model. Categories without enough
examples fall back to layer 1 alone. Refit is cheap (one pass over the
features) and runs when a batch of new analysis arrives, at most every few
seconds.

**Combining with names.** Names written by the sample's creator are usually
right, so *(Claude's calls)*:
- Category: a strong category word in the **file name or its parent folder**
  ("Kicks/Kick 01.wav") wins; otherwise the audio result wins when it is
  confident; otherwise a category word from a higher folder is used;
  otherwise no category.
- Kind: a loop/one-shot word at **any level** wins ("One Shots/", "Drum
  Loops/" are reliable); otherwise the audio decides.
- BPM: a BPM in the name at any level wins (folder BPMs apply to loops only);
  otherwise the detected one. A detected loop BPM is snapped to the tempo
  that makes the loop a whole number of bars when that is within ~2 %.
- Key: from the file name or parent folder (as today) wins; otherwise the
  detected key, only for tonal loops with a clear margin.
So on a well-organized library the audio mostly fills gaps and fixes vague
names; on a messy one it does most of the work.

**Several categories.** `Tags.category: Option<Category>` becomes a set (a
`u32` bitmask over the 17 categories). A sample gets every category that has
real support: each strong category word in the file name or parent folder;
the audio's best category when confident, plus a runner-up whose score is
close to it; a higher-folder word only when nothing above gave a category.
The "wins" rules above decide *ordering* (which tag is shown first at the
bottom) rather than throwing evidence away, except that audio never adds a
category that contradicts a name too strongly (e.g. a file named "Kick" is
not also tagged HiHat). *(Claude's call on the exact rule; owner asked for
multiple tags.)* Effects elsewhere:
- Tag chips and Library groups list a sample under each of its categories;
  counts count it once per category, so they can add up to more than the
  total.
- The chip filter already ORs categories, so nothing else changes there.

### Cache

A new file `analysis.bin` next to `index.bin`, in the same hand-rolled
little-endian style (`scan.rs`): magic, format version, `ANALYSIS_VERSION`
(bumped whenever features change, which triggers re-analysis), then per sample
root index + relative path + size + mtime + quantized features (one byte each)
+ BPM/key/note. About 60–80 bytes per sample (~10 MB for 155k). An entry is
reused when path, size and mtime match. Entries of offline roots are kept, like
`index.bin`.

### Background work and resources

Modelled on how Ableton's browser and sample organizers like XO behave: the
browser is usable at once from what's already known (names), a first full
pass runs in the background with visible progress, and what you're looking at
is handled first. *(Claude's call, with the owner's direction: "some loading on
first load and then some minor loading in the background".)*

- **First run:** full speed, with progress in the top bar and a **Pause**
  button next to it (for when you're producing off the same drive). Paused
  state is remembered until clicked again or the app restarts.
- **Later starts:** only new or changed files; usually seconds, often nothing.
- **On demand:** the sample you select is analyzed right away if it hasn't
  been (decoding for the preview is reused, so it costs nothing extra), and
  the currently visible list goes to the front of the queue.
- A small pool: `max(1, cores / 2)` threads, so the machine stays responsive.
- Reading the drive is the bottleneck for big libraries; analysis per file is a
  few ms.
- Memory: each worker holds at most 30 s of mono audio. Features stay in
  memory for the classifier (~4 MB at one byte per feature).
- Results arrive in batches; the UI recounts groups and refreshes the list at
  most about once per second while analysis runs, and not at all after.
- Pausing: analysis stops when the window is closed and continues next start.

### Dice (shuffle)

- A small die icon at the right end of the tag-chip row (drawn with the
  painter, since the default fonts have no die glyph).
- Click: the list order becomes a shuffle (a new random seed each click). The
  Name/Size header shows no sort arrow; clicking a header goes back to
  sorting.
- The shuffle is a sort by a hash of (sample id, seed), so it stays the same
  while you filter, search or arrow through it, and costs the same as the
  size sort. No new dependency: the seed comes from the clock.

### UI

- Top bar, while analyzing: a small "Analyzing 12,345 / 155,212" with the
  existing spinner and a Pause/Resume button. Nothing when done.
- Tags at the bottom show the final result as now; BPM/key/note that came
  from the audio look the same as ones from names (no extra UI).
- **Settings**: a gear button at the right of the top bar opens a small window:
  - Output device: "System default" plus the devices the OS lists (via
    `rodio`'s `cpal`). If the saved device is missing, use the default and
    say so in the status line.
  - Analyze audio: on/off (off = names only, as today).
  - "Analyze again": clears the analysis cache and starts over.
  Saved to `settings.txt` (plain `key=value`) in the data folder.

### Code layout

- `src/analysis/mod.rs`: worker pool, queue, batching, events (like `Indexer`).
- `src/analysis/features.rs`: decoding to mono and feature extraction.
- `src/analysis/classify.rs`: kind rules, category rules, learned Gaussians,
  combining with name tags.
- `src/analysis/cache.rs`: `analysis.bin`.
- `src/settings.rs`: settings file and output-device listing.
- `library.rs`: lets analysis update a sample's tags in place and recount;
  categories as a set; `SortKey::Shuffle(seed)`.
- `naming.rs`: returns every supported category, not just the best one.
- `audio.rs`: `Preview` opens the chosen device; decoding split so analysis
  can request mono + 30 s.

The owner allowed refactoring existing code where it makes this cleaner.

### Testing

- Unit tests on synthesized sounds: a pitched sine sweep (kick), a noise burst
  through a high-pass (hihat), a long low sine (808), a click loop at 120 BPM
  of 4 bars (loop, 120), a sustained chord (tonal, key).
- Cache round-trip and corrupt-file tests, like `scan.rs`.
- An ignored evaluation test that, given a folder, compares audio-only
  results against file-name tags and prints a confusion table and BPM
  accuracy. To avoid fitting one collection, it scores **per pack**: the
  learned layer for a pack is trained only on the other packs, and rules are
  checked on packs not looked at while writing them. No downloads needed.
- Targets on the owner's library (audio only, against file-name labels, on
  samples where layer 1 doesn't abstain): at least 90 % right across the drum
  categories and 808 vs bass; loop vs one-shot at least 95 %; detected BPM
  within 2 % (half/double counted as wrong) for at least 90 % of loops that
  have a BPM in their name. *(Claude's call, to give tuning an end.)*
- Timing: the ignored perf test reports features/second.

## Left to the builder

- Exact feature list, thresholds and weights, within the shape above.
- Batch sizes and refresh timing.
- How the visible-scope-first ordering is implemented.
- Settings window layout details.
