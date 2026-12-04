# Contributing

Bug reports, ideas and pull requests are welcome. For anything bigger than a
small fix, open an issue first so we can agree on the approach.

## Ground rules

- **Fast and light.** Nothing heavy on the UI thread, nothing that redraws or
  uses CPU while the app is idle.
- **Offline.** No network access, accounts, telemetry or AI services.
- **Cross-platform.** Changes should work on macOS, Windows and Linux. CI
  builds and tests all three.
- **Simple UI.** It's a browser, not a DAW. Features earn their place.

## Before opening a pull request

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
cargo deny check      # if you changed dependencies (cargo install cargo-deny)
```

New behavior comes with a test. Audio test signals are generated in code
(`src/analysis/features.rs`, `synth`), so tests need no sample files.

## Audio analysis

Analysis code lives in `src/analysis/`. If you change anything that alters
the stored results (features, tempo, key, the cache layout), bump
`ANALYSIS_VERSION` in `src/analysis/cache.rs` so libraries get re-analyzed.

To measure tagging accuracy against a real library (scored per pack, with the
model fitted on the other packs):

```sh
export CRATEDIG_EVAL_DIR=/path/to/samples
export CRATEDIG_EVAL_CACHE=/tmp/cratedig-eval.bin
cargo test --release eval_analyze -- --ignored --nocapture   # analyze (a few minutes)
cargo test --release eval_library -- --ignored --nocapture   # score (seconds)
```

## Code map

The source is a stack of layers; a test (`layers` in `src/main.rs`) fails if a
module uses a layer above it.

| Path | What it does |
| --- | --- |
| `src/ui/` | The window: `mod.rs` holds the state and actions, one file per part of the screen |
| `src/analysis/` | Audio features, tempo/key, classification, analysis cache, background analyzer |
| `src/library/` | Folder scanning, tags from file names, the in-memory index and search |
| `src/audio.rs` | Decoding, waveform peaks, playback |
| `src/store/` | Where data lives, safe writes, cache file encoding, favorites, settings |

Security: see [SECURITY.md](SECURITY.md). Treat audio and cache files as
untrusted, add no `unsafe` (the compiler refuses it) and no network access.
New dependencies must pass `cargo deny check`.

## Releases

Pushing a `v*` tag builds a universal macOS app and a Windows exe into a draft
GitHub release (`.github/workflows/release.yml`). `packaging/macos/bundle.sh`
builds the macOS app locally; `packaging/macos/dev.sh` installs your checkout
as "Pro Elite Sample Browser Dev" in `~/Applications` and opens it, for trying changes.

The icon's source is `packaging/icon/icon.png`; after changing it, run
`packaging/icon/build.sh` (on a Mac) and commit the icon files it writes.

By contributing you agree your work is licensed under GPL-3.0-or-later.
