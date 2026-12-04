# cratedig

A fast, lightweight sample browser for your own sample library, laid out like
Ableton's browser. Point it at your sample folders, search and filter by type,
preview instantly, and drag files straight into FL Studio (or any DAW).

- Opens instantly from a cached index; rescans in the background
- ~150k samples: search in a few milliseconds, ~20 MB of index in memory
- No work when idle: redraws only on input, audio device closes after 20 s of silence
- Tags (One Shot / Loop, Kick / Snare / ..., BPM, key) guessed from file and folder names
- Favorites (click the heart on a row; the heart chip shows only favorites), folder tree, sort by name or size
- Formats: WAV, AIFF, FLAC, MP3, OGG

## Build and run

Needs Rust (https://rustup.rs).

```sh
cargo run --release -- "/Volumes/Crucial X9/@PACKS"
```

Folders passed on the command line are added to **Places** and remembered.
You can also drop a folder onto the window. The built app is
`target/release/cratedig`.

## Keys

| Key | Action |
| --- | --- |
| ↑ / ↓ | Move through the list (previews when **Preview** is on) |
| Space | Play / stop the selected sample |
| Cmd+F (Ctrl+F) | Search |
| Esc | Clear the search |

Right-click a sample to add it to Favorites, Show in Finder or Copy Path.
Right-click a place to remove it (files are never touched).

## Where data lives

`~/Library/Application Support/cratedig/` on macOS: `places.txt`,
`labels.tsv` (both plain text) and `index.bin` (the cache; safe to delete).

## Code map

| File | What it does |
| --- | --- |
| `src/naming.rs` | Tags from file/folder names |
| `src/library.rs` | In-memory index: path arena, folder ranges, search, sort |
| `src/scan.rs` | Folder walking, cache file, background indexer |
| `src/audio.rs` | Decoding, waveform peaks, playback |
| `src/favorites.rs` | Favorites (hearts) |
| `src/drag_out.rs` | Dragging files into other apps (macOS, Windows) |
| `src/app.rs` | The window |

`cargo test` runs the test suite; `cargo test --release -- --ignored --nocapture`
prints timings for a 155k-file library.
