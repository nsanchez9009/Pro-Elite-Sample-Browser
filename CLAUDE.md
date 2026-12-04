# cratedig: context for Claude Code

Shown to people as "Pro Elite Sample Browser" (window title, app bundle, exe, README). Internally still
cratedig: crate, binary, data folder, bundle id, local folder. GitHub repo: nsanchez9009/Pro-Elite-Sample-Browser.
Don't rename the data folder.

Open-source (GPL-3.0-or-later) sample browser laid out like Ableton's browser:
Places + Library sidebar, Name/Size list, tags + waveform + playback at the
bottom. For anyone who makes music; macOS and Windows releases, Linux from source.
Owner is new-ish to the stack: explain decisions in plain chat, keep internal notes terse.
Solo project: open source (GPL) but no outside contributions. Docs: README (short) + this file only;
don't add CONTRIBUTING/SECURITY/other docs.

## Decided (don't revisit)
- Rust + egui (eframe, glow). Near-zero resources; no idle repaints or CPU.
- Super basic UI, no fluff; effort goes to code quality.
- No hover tooltips/hints (owner removed them). Only exception: full text of a cut-off status message.
- Fully offline: no network, accounts, telemetry or AI services, ever.
- Pure-Rust, cross-platform dependencies; don't tune to one person's library.

## Layers (enforced by `layers::modules_only_use_lower_layers` in main.rs)
```
ui/        window. mod.rs = App state, Action enum (collected while drawing, applied after),
           background polling, `slim` layout (< 600 px: sidebar → top-bar drop-down, no Size);
           top_bar/sidebar/list/bottom_bar = `impl App` per screen part;
           widgets, theme (Dark/Light `Palette`; read colors via `theme::pal()`, never hard-code),
           platform (OS wording, reveal), format, drag_out, widen (edge tab: widen/snap back),
           frame (borderless: drag bars, close, edge resize except macOS)
analysis/  listening: features (STFT/YIN/onsets/MFCC), tempo (bpm-key, tempo only),
           keynet (loop keys: KeyNet CNN, MIT weights in assets/keynet, librosa-equal CQT), classify (rules +
           softmax model, `combine` merges with names), cache (analysis.bin), mod (Analyzer
           workers), eval (ignored accuracy harness)
library/   mod (index, search, filters, favorites flags), naming (tags from names), scan (walk, index.bin)
audio.rs   decode (symphonia), peaks, playback (rodio)
store/     data dir, write_atomic, places; binary (cache encoding), favorites, settings
```
Allowed: store → nothing; audio → nothing; library → store; analysis → audio, library, store;
ui → all. A new top-level module needs a line in `ALLOWED`.

## Adding a feature
1. Branch off main (`feature/<name>`). Confirm scope with the owner in plain words first.
2. Put code in the lowest layer that can own it; UI only draws and emits `Action`s.
3. Test first (watch it fail). Audio tests use `analysis::features::synth`, no sample files.
4. `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`,
   `cargo clippy --all-targets --target x86_64-pc-windows-msvc -- -D warnings`,
   `cargo deny check` if dependencies changed.
5. README only if users need it (keep it tiny, casual, no internals); this file for structure.
6. Commit (noreply email), then ASK before push, merge, tag/release, or repo settings.
   Prefer push branch → PR → CI green → merge.

## Security checklist (every change)
- Untrusted inputs: audio files, index.bin, analysis.bin, places/favorites/settings text,
  window.ron (eframe reads it; bad file → defaults),
  dropped paths, CLI args. Malformed → Err/skip, never panic, never huge allocation
  (use `store::binary::Reader`: counts are bounded by remaining bytes). Add a damaged-input test.
- Decoding runs under `guarded` (catch_unwind); release must stay `panic = "unwind"` (const assert).
- No `unsafe` (forbidden in Cargo.toml). No network crates. No shelling out except `reveal`.
- Never write to sample folders; only the data dir, via `store::write_atomic`.
- New dependency: pure Rust, license in deny.toml allow-list, justify it in the commit.
- Changing stored analysis results → bump `ANALYSIS_VERSION`; cache layout → bump its format.
- Workflows: actions pinned to SHAs; default `contents: read`.

## Conventions
- egui 0.38: `App::ui`, `Panel::left(..).show(ui, ..)`, `ui.scope_id()` (not `ui.id()`/`Id::new`).
  Check the crate source in `~/.cargo/registry` when unsure.
- Accuracy eval: `CRATEDIG_EVAL_DIR=<samples> CRATEDIG_EVAL_CACHE=/tmp/e.bin cargo test --release
  eval_analyze -- --ignored --nocapture`, then `eval_library` (same). Last: drums ~49 %,
  loop/one-shot 99 %, BPM 81 %. Keys: `dump_keys` (same env + CRATEDIG_KEY_DUMP=out.tsv) →
  melodic loops right-or-relative 78 %; KEY_MIN_CONF 0.2 keeps 93 % of them. KeyNet ~2.7× analysis time.
- macOS app: `packaging/macos/bundle.sh VERSION`. Release: push tag `v*` → draft release.
- Owner tries builds via `packaging/macos/dev.sh` (→ ~/Applications/Pro Elite Sample Browser Dev.app). Rerun it
  after finishing a change so the owner's copy is current. Icon: replace packaging/icon/icon.png (owner's own picture),
  run packaging/icon/build.sh.

## Backlog (known, deferred)
- Paused analysis still wakes (10 Hz coordinator, 4 Hz workers, Progress repaint/s).
- Removed Places' records stay in analysis.bin until Analyze again.
- Offline Places' never-analyzed files retried each launch; unreadable files rewrite the cache each launch.
- clear_cache/Drop join on UI thread (~1-2 s refit); output_devices() enumerates on UI thread.
- Existing-but-unopenable output device → no sound instead of default.
- MFCCs not comparable across sample rates; steady drones named loops get a length-derived BPM.
- Drag-out unsupported on Linux. Exe icon (build.rs, winresource) only verified by Windows CI. macOS app ad-hoc signed, not notarized.
