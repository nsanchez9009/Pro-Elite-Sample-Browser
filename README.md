# Pro Elite Sample Browser

A fast, free sample browser for the samples you already have. Point it at your
folders, find sounds fast, preview them, and drag them into your DAW.

- Tags your samples automatically: kick, snare, 808, loop, BPM, key
- Instant search, even with 100k+ samples
- Pin it on top and keep it slim beside your DAW
- Works offline, never touches your files

## Download

Get it from [Releases](https://github.com/nsanchez9009/Pro-Elite-Sample-Browser/releases).

**Mac:** move the app to Applications. The first time, macOS blocks it: go to
**System Settings → Privacy & Security** and click **Open Anyway**.

**Windows:** run the exe. If SmartScreen warns you, click **More info → Run anyway**.

## Use

Drag a sample folder onto the window. Click a sample to hear it, drag it into
your DAW. Space plays/stops, arrow keys move through the list. Click **Key** to
see only loops and sounds in your track's key (or its relative), surest first.

## Build it yourself

Install [Rust](https://rustup.rs), then `cargo run --release`.
(Linux also needs `libasound2-dev`.)

## License

Free and open source under GPL-3.0. Fork it if you want.
