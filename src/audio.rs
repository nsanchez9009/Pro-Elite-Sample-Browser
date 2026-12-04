//! Previewing samples: decoding off the UI thread, waveform peaks, playback.
//!
//! A file is decoded once into memory; the same buffer feeds playback and the
//! waveform. The audio device is opened on the first preview and closed again
//! after a short idle period, so an idle cratedig holds no audio resources.

use std::fs::File;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use rodio::Source;
use rodio::buffer::SamplesBuffer;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Longer files are cut off here; sample libraries are mostly seconds long,
/// and this bounds memory (2 min of stereo 48 kHz ≈ 46 MB).
const MAX_PREVIEW: Duration = Duration::from_secs(120);
/// Resolution of the waveform overview.
const PEAK_BUCKETS: usize = 1024;
/// Close the audio device after this long without playing anything.
const DEVICE_IDLE: Duration = Duration::from_secs(20);

/// A decoded file, ready to play.
pub struct Clip {
    source: SamplesBuffer,
    pub duration: Duration,
    /// Loudest absolute sample per bucket across all channels, in 0..=1.
    pub peaks: Vec<f32>,
}

impl Clip {
    fn new(samples: Vec<f32>, channels: NonZero<u16>, rate: NonZero<u32>) -> Self {
        let frames = samples.len() / usize::from(channels.get());
        let duration = Duration::from_secs_f64(frames as f64 / f64::from(rate.get()));
        let peaks = peaks(&samples, usize::from(channels.get()), PEAK_BUCKETS);
        Self {
            source: SamplesBuffer::new(channels, rate, samples),
            duration,
            peaks,
        }
    }
}

pub fn decode(path: &Path) -> Result<Clip, String> {
    let (samples, channels, rate) = decode_interleaved(path, MAX_PREVIEW)?;
    Ok(Clip::new(samples, channels, rate))
}

/// The first `max` of `path`, mixed down to one channel, and its sample rate.
#[cfg(test)]
pub fn decode_mono(path: &Path, max: Duration) -> Result<(Vec<f32>, u32), String> {
    let mut mono = Vec::new();
    let rate = decode_mono_into(path, max, &mut mono)?;
    Ok((mono, rate))
}

/// Like `decode_mono`, into `mono` (cleared first), so a caller decoding many
/// files can reuse one buffer. Mixes as it decodes, so memory stays at one
/// channel's worth.
pub fn decode_mono_into(path: &Path, max: Duration, mono: &mut Vec<f32>) -> Result<u32, String> {
    mono.clear();
    let (_, rate) = decode_with(path, max, |chunk, ch, expected| {
        if mono.is_empty() {
            mono.reserve(expected);
        }
        if ch == 1 {
            mono.extend_from_slice(chunk);
        } else {
            let scale = 1.0 / ch as f32;
            mono.extend(chunk.chunks_exact(ch).map(|f| f.iter().sum::<f32>() * scale));
        }
    })?;
    Ok(rate.get())
}

/// Interleaved samples, channel count and sample rate.
type Decoded = (Vec<f32>, NonZero<u16>, NonZero<u32>);

/// Decodes up to `max` of audio as interleaved samples.
fn decode_interleaved(path: &Path, max: Duration) -> Result<Decoded, String> {
    let mut samples: Vec<f32> = Vec::new();
    let (channels, rate) = decode_with(path, max, |chunk, ch, expected| {
        if samples.capacity() == 0 {
            samples.reserve_exact(expected * ch);
        }
        samples.extend_from_slice(chunk);
    })?;
    Ok((samples, channels, rate))
}

/// Decodes up to `max` of `path`, handing `sink` each packet's interleaved
/// samples (whole frames only), the channel count, and how many frames to
/// expect in all (a capacity hint).
fn decode_with(
    path: &Path,
    max: Duration,
    mut sink: impl FnMut(&[f32], usize, usize),
) -> Result<(NonZero<u16>, NonZero<u32>), String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| format!("unsupported file: {e}"))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or("no audio in this file")?;
    let track_id = track.id;
    let track_frames = track.num_frames;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or("no audio in this file")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| format!("unsupported codec: {e}"))?;

    let mut scratch: Vec<f32> = Vec::new();
    // (channels, rate, frame limit, frames to expect)
    let mut format_info: Option<(NonZero<u16>, NonZero<u32>, usize, usize)> = None;
    let mut frames_done = 0;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // Some files end without a clean end-of-stream marker.
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(buf) => buf,
            // A damaged packet: skip it, keep the rest.
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        };
        let (channels, _, limit, expected) = match format_info {
            Some(info) => info,
            None => {
                let spec = buf.spec();
                let channels = u16::try_from(spec.channels().count())
                    .ok()
                    .and_then(NonZero::new)
                    .ok_or("bad channel count")?;
                let rate = NonZero::new(spec.rate()).ok_or("bad sample rate")?;
                let limit = (max.as_secs_f64() * f64::from(rate.get())) as usize;
                let expected = track_frames.map_or(limit, |n| (n as usize).min(limit));
                *format_info.insert((channels, rate, limit, expected))
            }
        };
        let ch = usize::from(channels.get());
        scratch.resize(buf.samples_interleaved(), 0.0);
        buf.copy_to_slice_interleaved(&mut scratch[..]);
        let frames = (scratch.len() / ch).min(limit - frames_done);
        sink(&scratch[..frames * ch], ch, expected);
        frames_done += frames;
        if frames_done >= limit {
            break;
        }
    }

    let (channels, rate, _, _) = format_info.ok_or("the file has no audio")?;
    Ok((channels, rate))
}

/// Peak level of interleaved `samples` in `buckets` equal slices of time.
pub fn peaks(samples: &[f32], channels: usize, buckets: usize) -> Vec<f32> {
    let frames = samples.len() / channels.max(1);
    if frames == 0 || buckets == 0 {
        return Vec::new();
    }
    let buckets = buckets.min(frames);
    (0..buckets)
        .map(|b| {
            let from = b * frames / buckets * channels;
            let to = (b + 1) * frames / buckets * channels;
            samples[from..to]
                .iter()
                .fold(0.0_f32, |peak, &s| peak.max(s.abs()))
                .min(1.0)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Background decoding

/// Decodes on a worker thread. Only the newest request matters: when the
/// user arrows through a list, stale requests are skipped, not decoded.
pub struct Loader {
    tx: Sender<(u64, PathBuf)>,
    rx: Receiver<(u64, Result<Arc<Clip>, String>)>,
    latest: u64,
}

impl Loader {
    pub fn new(wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (req_tx, req_rx) = mpsc::channel::<(u64, PathBuf)>();
        let (res_tx, res_rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("cratedig-decode".into())
            .spawn(move || {
                while let Ok(mut req) = req_rx.recv() {
                    loop {
                        match req_rx.try_recv() {
                            Ok(newer) => req = newer,
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => return,
                        }
                    }
                    let (id, path) = req;
                    if res_tx.send((id, decode(&path).map(Arc::new))).is_err() {
                        return;
                    }
                    wake();
                }
            })?;
        Ok(Self {
            tx: req_tx,
            rx: res_rx,
            latest: 0,
        })
    }

    /// Asks for `path` to be decoded; returns the request id.
    pub fn request(&mut self, path: PathBuf) -> u64 {
        self.latest += 1;
        // If the worker is gone, `poll` reports nothing and previews just
        // don't play; nothing else to do here.
        let _ = self.tx.send((self.latest, path));
        self.latest
    }

    /// The result of the newest request, once it is ready.
    pub fn poll(&self) -> Option<(u64, Result<Arc<Clip>, String>)> {
        std::iter::from_fn(|| self.rx.try_recv().ok())
            .filter(|(id, _)| *id == self.latest)
            .last()
    }
}

// ---------------------------------------------------------------------------
// Playback

/// Names of the system's audio outputs, sorted, without duplicates.
pub fn output_devices() -> Vec<String> {
    use rodio::cpal::traits::HostTrait;
    let mut names: Vec<String> = rodio::cpal::default_host()
        .output_devices()
        .map(|devs| devs.map(|d| d.to_string()).collect())
        .unwrap_or_default();
    names.sort();
    names.dedup();
    names
}

/// The device to open for the `wanted` name: `Ok(None)` means the system
/// default; `Err` means `wanted` isn't connected (play on the default and
/// tell the user).
pub fn pick_device<'a>(available: &'a [String], wanted: Option<&str>) -> Result<Option<&'a str>, String> {
    match wanted {
        None => Ok(None),
        Some(w) => available
            .iter()
            .find(|a| *a == w)
            .map(|a| Some(a.as_str()))
            .ok_or_else(|| format!("\"{w}\" isn't connected; playing on the default output")),
    }
}

/// Opens `name`, or the default device when `name` isn't connected (the app
/// tells the user about that once, via `pick_device`).
fn open_sink(name: Option<&str>) -> Result<rodio::MixerDeviceSink, String> {
    use rodio::cpal::traits::HostTrait;
    let default =
        || rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| format!("no audio output: {e}"));
    let Some(name) = name else {
        return default();
    };
    let device = rodio::cpal::default_host()
        .output_devices()
        .ok()
        .and_then(|mut devs| devs.find(|d| d.to_string() == name));
    match device {
        Some(d) => rodio::DeviceSinkBuilder::from_device(d)
            .and_then(rodio::DeviceSinkBuilder::open_stream)
            .map_err(|e| format!("can't open {name}: {e}")),
        None => default(),
    }
}

struct Output {
    sink: rodio::MixerDeviceSink,
    player: Option<rodio::Player>,
}

/// Plays one clip at a time.
/// The clip from `start` to its end, then the whole clip over and over.
fn looping_source(clip: &Clip, start: Duration) -> Result<impl Source + use<>, String> {
    let mut first = clip.source.clone();
    if !start.is_zero() {
        first.try_seek(start).map_err(|e| format!("can't seek: {e}"))?;
    }
    let whole = clip.source.clone();
    let rest = std::iter::repeat_with(move || whole.clone());
    Ok(rodio::source::from_iter(std::iter::once(first).chain(rest)))
}

/// Where in the clip playback is, given time played since its start.
fn playhead(played: Duration, duration: Duration, looping: bool) -> Duration {
    match (looping, duration.as_nanos()) {
        (false, _) => played,
        (true, 0) => Duration::ZERO,
        (true, d) => Duration::from_nanos((played.as_nanos() % d) as u64),
    }
}

pub struct Preview {
    output: Option<Output>,
    /// Output device by name; `None` = system default.
    device: Option<String>,
    /// Where in the clip the current player started; the player counts its
    /// position from there.
    start: Duration,
    /// Length of the clip playing.
    duration: Duration,
    /// Repeat previews until stopped.
    looping: bool,
    last_active: Instant,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            output: None,
            device: None,
            duration: Duration::ZERO,
            looping: false,
            start: Duration::ZERO,
            last_active: Instant::now(),
        }
    }
}

impl Preview {
    /// Plays `clip` from `start` (clamped to its end).
    pub fn play(&mut self, clip: &Clip, start: Duration) -> Result<(), String> {
        // Seek the in-memory buffer before handing it over: instant, and
        // unlike seeking the player it never waits on the audio thread.
        let start = start.min(clip.duration);
        let output = match &mut self.output {
            Some(o) => o,
            None => {
                let mut sink = open_sink(self.device.as_deref())?;
                sink.log_on_drop(false);
                self.output.insert(Output { sink, player: None })
            }
        };
        // A fresh player per preview: dropping the old one stops it at once.
        let player = rodio::Player::connect_new(output.sink.mixer());
        if self.looping {
            player.append(looping_source(clip, start)?);
        } else {
            let mut source = clip.source.clone();
            if !start.is_zero() {
                source.try_seek(start).map_err(|e| format!("can't seek: {e}"))?;
            }
            player.append(source);
        }
        output.player = Some(player);
        self.start = start;
        self.duration = clip.duration;
        self.last_active = Instant::now();
        Ok(())
    }

    /// Repeat from the next `play` on.
    pub fn set_looping(&mut self, on: bool) {
        self.looping = on;
    }

    /// Uses `name` for the next preview; the open device, if any, is closed.
    pub fn set_device(&mut self, name: Option<String>) {
        if self.device != name {
            self.device = name;
            self.output = None;
        }
    }

    pub fn stop(&mut self) {
        if let Some(o) = &mut self.output {
            o.player = None;
        }
        self.last_active = Instant::now();
    }

    pub fn is_playing(&self) -> bool {
        self.output
            .as_ref()
            .and_then(|o| o.player.as_ref())
            .is_some_and(|p| !p.empty())
    }

    pub fn position(&self) -> Option<Duration> {
        let player = self.output.as_ref()?.player.as_ref()?;
        (!player.empty()).then(|| playhead(self.start + player.get_pos(), self.duration, self.looping))
    }

    /// Closes the audio device once nothing has played for a while.
    /// Returns how long until it should be checked again, if the device is open.
    pub fn release_if_idle(&mut self) -> Option<Duration> {
        self.output.as_ref()?;
        if self.is_playing() {
            self.last_active = Instant::now();
            return Some(DEVICE_IDLE);
        }
        let idle = self.last_active.elapsed();
        if idle >= DEVICE_IDLE {
            self.output = None;
            None
        } else {
            Some(DEVICE_IDLE.saturating_sub(idle))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_device_falls_back() {
        let available = vec!["A".to_owned()];
        assert!(pick_device(&available, Some("B")).is_err());
        assert_eq!(pick_device(&available, Some("A")), Ok(Some("A")));
        assert_eq!(pick_device(&available, None), Ok(None));
    }

    #[test]
    fn peaks_of_stereo() {
        // 4 frames, 2 channels.
        let s = [0.1, -0.2, 0.5, 0.0, -0.9, 0.3, 0.2, 0.2];
        assert_eq!(peaks(&s, 2, 2), vec![0.5, 0.9]);
        // More buckets than frames: one bucket per frame.
        assert_eq!(peaks(&s, 2, 100).len(), 4);
        assert!(peaks(&[], 2, 10).is_empty());
    }

    fn write_wav(path: &Path, rate: u32, channels: u16, frames: &[i16]) {
        let data_len = u32::try_from(frames.len() * 2).unwrap();
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16_u32.to_le_bytes());
        b.extend_from_slice(&1_u16.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        b.extend_from_slice(&(channels * 2).to_le_bytes());
        b.extend_from_slice(&16_u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for s in frames {
            b.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn decodes_wav() {
        let path = std::env::temp_dir().join(format!("cratedig-decode-{}.wav", std::process::id()));
        let samples: Vec<i16> = (0..8000)
            .map(|i| if i % 2 == 0 { 16384 } else { -16384 })
            .collect();
        write_wav(&path, 8000, 2, &samples);
        let clip = decode(&path).unwrap();
        assert_eq!(clip.duration, Duration::from_millis(500));
        assert!(!clip.peaks.is_empty());
        let peak = clip.peaks[0];
        assert!((peak - 0.5).abs() < 0.01, "{peak}");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn decode_mono_caps_length() {
        let path = std::env::temp_dir().join(format!("cratedig-long-{}.wav", std::process::id()));
        let rate = 8000;
        let samples: Vec<i16> = (0..rate * 40).map(|i| ((i % 100) as i16 - 50) * 100).collect();
        write_wav(&path, rate, 1, &samples);
        let (mono, r) = decode_mono(&path, Duration::from_secs(30)).unwrap();
        assert_eq!(r, rate);
        assert_eq!(mono.len(), rate as usize * 30);
        // Stereo is mixed down to one channel.
        let stereo: Vec<i16> = (0..rate * 2).flat_map(|_| [1000_i16, 3000]).collect();
        write_wav(&path, rate, 2, &stereo);
        let (mono, _) = decode_mono(&path, Duration::from_secs(30)).unwrap();
        assert_eq!(mono.len(), rate as usize * 2);
        assert!((mono[10] - 2000.0 / 32768.0).abs() < 1e-3, "{}", mono[10]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn decode_errors_are_messages() {
        assert!(decode(Path::new("/definitely/not/here.wav")).is_err());
        let path = std::env::temp_dir().join(format!("cratedig-bad-{}.wav", std::process::id()));
        std::fs::write(&path, b"not audio at all").unwrap();
        assert!(decode(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn loader_returns_newest_only() {
        let mut loader = Loader::new(|| {}).unwrap();
        loader.request("/nope/1.wav".into());
        let last = loader.request("/nope/2.wav".into());
        let deadline = Instant::now() + Duration::from_secs(5);
        let got = loop {
            if let Some(r) = loader.poll() {
                break r;
            }
            assert!(Instant::now() < deadline, "loader timed out");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(got.0, last);
        assert!(got.1.is_err());
    }

    #[test]
    fn looping_source_repeats_from_the_seek_point() {
        let one = NonZero::new(1).unwrap();
        let rate = NonZero::new(1000).unwrap();
        let clip = Clip::new((0..1000).map(|i| i as f32 / 1000.0).collect(), one, rate);
        let samples: Vec<f32> = looping_source(&clip, Duration::from_millis(500))
            .unwrap()
            .take(1500)
            .collect();
        assert!((samples[0] - 0.5).abs() < 0.01, "{}", samples[0]);
        assert!(samples[600].abs() < 0.2, "wrapped to the start: {}", samples[600]);
        assert_eq!(samples.len(), 1500);
    }

    #[test]
    fn playhead_wraps_when_looping() {
        let d = Duration::from_secs(2);
        assert_eq!(
            playhead(Duration::from_millis(4500), d, true),
            Duration::from_millis(500)
        );
        assert_eq!(
            playhead(Duration::from_millis(1500), d, true),
            Duration::from_millis(1500)
        );
        assert_eq!(
            playhead(Duration::from_millis(4500), d, false),
            Duration::from_millis(4500)
        );
        assert_eq!(
            playhead(Duration::from_millis(10), Duration::ZERO, true),
            Duration::ZERO
        );
    }
}
