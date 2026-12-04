# cratedig: context for Claude Code

## What this is
An open-source sample browser for the owner's own sample library, so FL Studio
(on Mac) gets what Ableton's browser has: search and filter samples by type,
preview instantly, drag into the DAW. Will be published on GitHub.

## Owner's requirements (decided, don't revisit)
- Looks basically like Ableton's browser: sidebar with Library
  categories, Places (folders); plain Name/Size list; tags + thin waveform at the
  bottom. Super basic, no extra features.
- Uses almost no resources; super optimized and fast. Rust + egui (eframe, glow).
- Process: UI first to set the scope, then the audio analysis.
- Owner doesn't want fluff and wants effort spent on code quality.

## Status (v1 written in a cloud session, Dec 2026)
- Done: indexing + cache, filename tagging, search/filters/sort, folder tree,
  favorites (hearts; replaced color labels, Dec 2026), preview playback, waveform, keyboard nav, drag-out.
- Verified on Linux: 31 tests pass, clippy clean, UI exercised under Xvfb,
  0% idle CPU. 155k-file benchmark: search 1–5 ms, ~19 MB index.
- NOT yet verified on macOS: audio playback (rodio/CoreAudio) and dragging
  files into FL Studio (`drag` crate, `src/drag_out.rs`). Check these first.

## Next steps
1. Set up the toolchain if missing: `xcode-select --install`, then rustup
   (`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`).
2. Run on the real library:
   `cargo run --release -- "/Volumes/Crucial X9/@PACKS"`
   (~155k files, mostly WAV, on an exFAT external SSD; `._*` files are skipped).
3. Fix whatever the owner reports from real use.
4. Then the audio-analysis phase: real BPM/key detection, audio-based
   classification (one-shot vs loop, kick/snare/...), "find similar". An earlier
   Python prototype did this with numpy (YIN pitch, autocorrelation tempo,
   Krumhansl-Kessler key, spectral features); port the ideas to Rust, run in
   the background, cache results keyed by path + size + mtime (`Entry.mtime`
   is already stored in the index cache for this).

## Code map
- `src/naming.rs`: tags from file/folder names (keyword weights by depth)
- `src/library.rs`: in-memory index (path arena, contiguous folder ranges,
  precomputed name order), search, sort
- `src/scan.rs`: folder walk, binary cache (`index.bin`), background indexer
  (shows cache first, rescans, keeps entries of offline roots)
- `src/audio.rs`: symphonia decode on a worker thread, peaks, rodio playback;
  audio device closes after 20 s idle
- `src/favorites.rs`, `src/store.rs`: favorites (seeded once from old labels.tsv), places, atomic writes
- `src/app.rs`: the UI (actions collected during drawing, applied after)
- Data: `~/Library/Application Support/cratedig/`

## Conventions
- `cargo fmt`, `cargo clippy --all-targets` (keep at zero warnings), `cargo test`.
- `cargo test --release -- --ignored --nocapture` prints 155k-file timings.
- Nothing heavy on the UI thread; nothing that repaints when idle.
- egui is 0.38 (API differs from older docs: `App::ui`, `Panel::left(..).show(ui, ..)`,
  `Id::unique`). Check the crate source in `~/.cargo/registry` when unsure.
