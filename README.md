# Pro Elite Sample Browser

A fast, lightweight sample browser for the sample library you already have.
Point it at your sample folders, search and filter by type, preview instantly,
and drag files straight into your DAW. Works with FL Studio, Ableton, Logic,
Reaper, or anything that accepts dropped audio files.

Runs on macOS and Windows (Linux builds from source).

- **Fast:** opens instantly from a cache; ~150k samples search in a few milliseconds
- **Light:** about 20 MB of memory for the index, no CPU use when idle
- **Tags itself:** one-shot or loop, kick / snare / hi-hat / 808 / ..., BPM and key,
  taken from file and folder names and from listening to the audio
- **Offline:** no account, no network, no AI service. Analysis runs on your machine.
- Favorites, folder tree, shuffle, looped preview, waveform seeking
- Formats: WAV, AIFF, FLAC, MP3, OGG

## Install

Download the latest release from the
[Releases page](https://github.com/nsanchez9009/Pro-Elite-Sample-Browser/releases).

**macOS:** unzip and move `Pro Elite Sample Browser.app` to Applications. The app isn't
notarized by Apple, so the first launch is blocked: open **System Settings →
Privacy & Security**, scroll down, and click **Open Anyway** next to it.
(Or run `xattr -dr com.apple.quarantine "/Applications/Pro Elite Sample Browser.app"` once.)

**Windows:** unzip and run `Pro Elite Sample Browser.exe`. SmartScreen may warn that the app is
unrecognized: click **More info → Run anyway**.

## Use

Drag a sample folder onto the window to add it to **Places**. It indexes
it, then listens to every file in the background to tag it (the progress shows
at the top; Pause stops it). Your files are never modified.

- Click a sample to preview it; drag it into your DAW
- Click the heart on a row to favorite it; the heart chip shows only favorites
- Tag chips at the top filter the list; click several to combine them
- The dice shuffles the list (click again for a new order)
- Right-click a sample to favorite it, show it in Finder / Explorer, or copy its path
- Right-click a place to remove it

| Key | Action |
| --- | --- |
| ↑ / ↓ | Move through the list (previews as you go) |
| Space | Play / stop the selected sample |
| Cmd+F / Ctrl+F | Search |
| Esc | Clear the search |

### Keep it beside your DAW

Click the **pin** (next to the gear) to keep the app on top of other windows,
then make it narrow and park it at the side of the screen. Below about 600 px
wide it switches to a slim layout: the sidebar becomes a button at the top left
(click it to pick a category or folder), and the Size column is hidden. The
little arrow on the right edge widens the window in one click so the folders
show; click it again to snap back. It remembers its size and place.
For a cleaner look, turn on **Borderless** in Settings: the title bar goes
away, you move the window by the dotted grip at the top left (or any empty
part of the top or bottom bar; the pointer turns into a hand), and the × at
the top right closes it. On macOS it can't float over an app
that is in full-screen mode; use a normal (maximized) window for your DAW.

**Settings** (gear icon) picks the audio output device, the theme (Dark, or a
mid-gray Light), a borderless window, and turns audio analysis on or off.

### How tagging works

Names come first: `Kick 03.wav` in a `Drums` folder is a kick. When a name
doesn't say, the app measures the sound (attack, decay, spectrum, pitch,
rhythm, tempo, key) and decides from that. It also learns from your own
library: the samples whose names are clear teach it what your kicks, snares
and 808s sound like, and it uses that to tag the rest. Audio-only guesses for
the drum type are right roughly half the time, so they are shown but never
replace what a name says. Loop vs one-shot from audio alone is about 99% right.

### Where data lives

The folder keeps the app's original name, cratedig.

| System | Folder |
| --- | --- |
| macOS | `~/Library/Application Support/cratedig/` |
| Windows | `%APPDATA%\cratedig\` |
| Linux | `~/.local/share/cratedig/` |

`places.txt`, `favorites.txt` and `settings.txt` are plain text. `window.ron`
holds the window's size and place. `index.bin` and `analysis.bin` are caches;
all three are safe to delete.

## Build from source

Needs [Rust](https://rustup.rs). On Linux, also the ALSA headers
(`libasound2-dev` on Debian/Ubuntu).

```sh
cargo run --release
```

You can pass sample folders on the command line to add them to Places:
`cargo run --release -- ~/Samples`.

Dragging samples into other apps works on macOS and Windows; on Linux it isn't
supported yet.

## Contributions

This is a personal project, so it doesn't take pull requests, issues or
feature requests. The code is open source: read it, build it, or fork it and
make your own version under the license below. Notes on the code are in
[DEVELOPMENT.md](DEVELOPMENT.md).

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
