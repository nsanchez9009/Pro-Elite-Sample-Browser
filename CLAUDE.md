# cratedig: context for Claude Code

Open-source (GPL-3.0-or-later) sample browser, laid out like Ableton's browser:
Places + Library sidebar, Name/Size list, tags + waveform + playback at the
bottom. For anyone who makes music; macOS and Windows releases, Linux from source.

## Decided (don't revisit)
- Rust + egui (eframe, glow). Near-zero resources; no idle repaints or CPU.
- Super basic UI, no fluff; effort goes to code quality.
- Fully offline: no network, accounts, telemetry or AI services, ever.
- Pure-Rust, cross-platform dependencies; don't tune to one person's library.

## Code map
- `src/naming.rs`: tags from file/folder names (keyword weights by depth)
- `src/library.rs`: index (path arena, folder ranges, name order), search, tag filters, favorites
- `src/scan.rs`: folder walk, `index.bin`, background indexer
- `src/analysis/`: `features.rs` (STFT/YIN/onsets/MFCC), `tempo.rs` (bpm-key; short clips tiled),
  `classify.rs` (rules + softmax model fitted on clearly named samples, `combine` merges with names),
  `cache.rs` (`analysis.bin`, 8-bit packed; bump `ANALYSIS_VERSION` on any result change),
  `mod.rs` (Analyzer: background workers, pause, priority), `eval.rs` (ignored accuracy harness)
- `src/audio.rs`: symphonia decode, peaks, rodio playback (loop, seek); device closes after 20 s idle
- `src/favorites.rs`, `src/settings.rs`, `src/store.rs`: saved state, atomic writes
- `src/ui/`: the UI. `mod.rs` = App state, actions (collected while drawing, applied after), background polling;
  `top_bar`/`sidebar`/`list`/`bottom_bar` = screen parts (`impl App`); `widgets`, `theme`, `platform` (OS wording, reveal), `format`, `drag_out`
- Packaging: `packaging/macos/` (bundle.sh, Info.plist), `.github/workflows/`

## Conventions
- `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (CI runs all three on mac/win/linux).
- Windows check from a Mac: `cargo clippy --all-targets --target x86_64-pc-windows-msvc`.
- Accuracy eval: see CONTRIBUTING.md (`eval_analyze`, then `eval_library`).
- egui 0.38: `App::ui`, `Panel::left(..).show(ui, ..)`, `ui.scope_id()` (not `ui.id()`/`Id::new`).
  Check the crate source in `~/.cargo/registry` when unsure.
- Commits use the GitHub noreply email.

## Known limits
- Audio-only drum-type tagging is ~50% right across packs (names are noisy labels);
  loop/one-shot ~99%. Names always win.
- Drag-out unsupported on Linux. macOS app is ad-hoc signed, not notarized.
