//! Whether the person's audio is voice, frame by frame: Silero VAD, run by
//! the speech engine the desk already links, on 16 kHz mono in 32 ms frames.
//!
//! Silero's own state lets go of a voice late: its probability stays over
//! the off threshold for about a hundred milliseconds after the last sound,
//! which on the endpoint bench put every Silero row 105 to 120 ms behind
//! its nominal pause. A person's wait starts at their last sound, so when
//! Silero lets go, the last voiced moment is found again in the run it just
//! closed: the end of the last 10 ms that rose clearly over the room's
//! noise. Silero decides whether it was voice; the level only says where it
//! ended.
//!
//! The model is Silero VAD v6 (MIT, snakers4/silero-vad,
//! `src/silero_vad/data/silero_vad.onnx`, SHA-256 f6f4407b…0b448e09b31),
//! bundled so a call never waits on a download to know when someone spoke.

use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};
use std::io::Write;
use std::sync::OnceLock;

const MODEL: &[u8] = include_bytes!("assets/silero_vad.onnx");
pub const RATE: u32 = 16_000;
/// One Silero window: 512 samples at 16 kHz.
pub const FRAME_SAMPLES: usize = 512;
pub const FRAME_MS: u64 = 32;
/// Silero's speech threshold; it lets go below this less 0.15.
const THRESHOLD: f32 = 0.5;
/// A 10 ms slice of audio, the grain the last voiced moment is found at.
const SLICE: usize = 160;
const SLICE_MS: u64 = 10;
/// The room's noise is learned from frames Silero calls silence, this far
/// toward each one that is near it, and a slice is voice when it is this far
/// over it. Silero calls a word's first frames silence too, so a frame well
/// over the floor moves it only slowly: a room that got louder, not a word.
const FLOOR_STEP: f32 = 0.05;
const FLOOR_RISE: f32 = 0.005;
const FLOOR_FOLLOWS_BELOW: f32 = 2.0;
const FLOOR_MARGIN: f32 = 3.2;
/// About -48 dBFS: under this, a slice is never voice, however quiet the room.
const MIN_VOICE_LEVEL: f32 = 0.004;
/// How far back from Silero's letting go the last sound is looked for: its
/// hangover and a little more, never into speech it heard plainly.
const LOOK_BACK_MS: u64 = 256;

/// One frame's verdict. Times are milliseconds of the stream, from its
/// first sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voice {
    /// Voice began at `at` (Silero needs two voiced frames to say so, and
    /// this is the first one's start).
    Began { at: u64 },
    /// Voice ended: last heard at `at`, and let go of by Silero at
    /// `released`, the end of the last frame it called voice.
    Ended { at: u64, released: u64 },
}

/// The bundled model, written once per process where the engine can open it.
fn model_path() -> Result<&'static str, String> {
    static WRITTEN: OnceLock<Result<(tempfile::TempPath, String), String>> = OnceLock::new();
    WRITTEN
        .get_or_init(|| {
            let mut file = tempfile::Builder::new()
                .prefix("hotline-silero-")
                .suffix(".onnx")
                .tempfile()
                .map_err(|error| format!("The voice detector could not be unpacked: {error}"))?;
            file.write_all(MODEL)
                .and_then(|()| file.flush())
                .map_err(|error| format!("The voice detector could not be unpacked: {error}"))?;
            let path = file.into_temp_path();
            let name = path
                .to_str()
                .ok_or("The voice detector's path is not text.")?
                .to_string();
            Ok((path, name))
        })
        .as_ref()
        .map(|(_, name)| name.as_str())
        .map_err(Clone::clone)
}

/// One stream's voice detector.
pub struct Vad {
    detector: VoiceActivityDetector,
    /// Samples not yet a whole frame.
    pending: Vec<f32>,
    /// Samples taken so far, which is the stream's clock.
    taken: u64,
    voiced: bool,
    floor: f32,
    /// Per 10 ms slice, its end in ms and its level, over the last twice
    /// [`LOOK_BACK_MS`].
    slices: std::collections::VecDeque<(u64, f32)>,
}

impl Vad {
    pub fn new() -> Result<Self, String> {
        let config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(model_path()?.to_string()),
                threshold: THRESHOLD,
                // Silence and onset are the endpointer's to judge; the
                // detector says only voice or not, per frame. The engine
                // reads zero as "its default" (half a second of silence), so
                // these are a millisecond, under one frame.
                min_silence_duration: 0.001,
                min_speech_duration: 0.001,
                window_size: FRAME_SAMPLES as i32,
                max_speech_duration: 60.0,
            },
            sample_rate: RATE as i32,
            num_threads: 1,
            provider: Some("cpu".into()),
            ..VadModelConfig::default()
        };
        let detector = VoiceActivityDetector::create(&config, 60.0)
            .ok_or("The voice detector could not be loaded.")?;
        Ok(Self {
            detector,
            pending: Vec::with_capacity(FRAME_SAMPLES),
            taken: 0,
            voiced: false,
            floor: MIN_VOICE_LEVEL / FLOOR_MARGIN,
            slices: std::collections::VecDeque::new(),
        })
    }

    /// The stream so far, in milliseconds.
    pub fn now_ms(&self) -> u64 {
        self.taken * 1000 / u64::from(RATE)
    }

    /// Takes more of the stream; `on_frame` hears every frame's end time and
    /// any change of voice at it, in order.
    pub fn push(&mut self, samples: &[f32], mut on_frame: impl FnMut(u64, Option<Voice>)) {
        for &sample in samples {
            self.pending.push(sample);
            if self.pending.len() == FRAME_SAMPLES {
                let frame = std::mem::take(&mut self.pending);
                let change = self.frame(&frame);
                self.pending = frame;
                self.pending.clear();
                on_frame(self.now_ms(), change);
            }
        }
    }

    /// PCM16 little-endian, as the wire carries it.
    pub fn push_pcm16(&mut self, pcm: &[u8], on_frame: impl FnMut(u64, Option<Voice>)) {
        let samples: Vec<f32> = pcm
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32_768.0)
            .collect();
        self.push(&samples, on_frame);
    }

    fn frame(&mut self, frame: &[f32]) -> Option<Voice> {
        let start = self.now_ms();
        self.taken += frame.len() as u64;
        self.detector.accept_waveform(frame);
        // Segments are the engine's way of handing back speech; the call
        // keeps its own audio, so they are let go at once.
        while !self.detector.is_empty() {
            self.detector.pop();
        }
        let voiced = self.detector.detected();
        let mut level_sum = 0.0;
        for (i, slice) in frame.chunks(SLICE).enumerate() {
            let level = (slice.iter().map(|s| s * s).sum::<f32>() / slice.len() as f32).sqrt();
            level_sum += level;
            self.slices
                .push_back((start + (i as u64 + 1) * SLICE_MS, level));
        }
        while self.slices.len() > (2 * LOOK_BACK_MS / SLICE_MS) as usize {
            self.slices.pop_front();
        }
        if !voiced {
            let level = level_sum / frame.chunks(SLICE).len().max(1) as f32;
            let step = if level < self.floor * FLOOR_FOLLOWS_BELOW {
                FLOOR_STEP
            } else {
                FLOOR_RISE
            };
            self.floor += (level - self.floor) * step;
        }
        let change = match (self.voiced, voiced) {
            (false, true) => Some(Voice::Began {
                at: start.saturating_sub(FRAME_MS),
            }),
            (true, false) => Some(Voice::Ended {
                at: self.last_sound(start),
                released: start,
            }),
            _ => None,
        };
        self.voiced = voiced;
        change
    }

    /// Where the voice Silero just let go of, at `released`, last rose over
    /// the room: the end of its last loud slice, at most [`LOOK_BACK_MS`]
    /// back. Loud only before that, it ended at least that far back. Never
    /// loud at all (a voice as quiet as the room), where Silero let go.
    fn last_sound(&self, released: u64) -> u64 {
        let level = (self.floor * FLOOR_MARGIN).max(MIN_VOICE_LEVEL);
        let earliest = released.saturating_sub(LOOK_BACK_MS);
        let last_loud = self
            .slices
            .iter()
            .rev()
            .filter(|(end, slice)| *end <= released && *slice > level)
            .map(|(end, _)| *end)
            .next();
        last_loud.map_or(released, |end| end.max(earliest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(ms: u64, amplitude: f32) -> Vec<f32> {
        (0..ms * 16)
            .map(|i| amplitude * (i as f32 * 0.07).sin() * (i as f32 * 0.011).sin().abs())
            .collect()
    }

    #[test]
    fn the_bundled_model_loads_and_hears_silence_as_silence() {
        let mut vad = Vad::new().expect("the bundled Silero model loads");
        let mut changes = Vec::new();
        vad.push(&vec![0.0; 16_000], |_, change| changes.extend(change));
        assert!(changes.is_empty(), "{changes:?}");
        assert_eq!(vad.now_ms(), 992, "whole frames only");
    }

    #[test]
    fn the_last_sound_is_found_in_the_run_silero_lets_go_of() {
        let mut vad = Vad::new().expect("the bundled Silero model loads");
        vad.push(&vec![0.0; 3200], |_, _| {});
        let ended = 200 + 100;
        let mut slices = vec![0.0; 3200];
        slices.extend(tone(100, 0.2));
        slices.extend(vec![0.0; 1600]);
        vad.slices.clear();
        for (i, slice) in slices.chunks(SLICE).enumerate() {
            let level = (slice.iter().map(|s| s * s).sum::<f32>() / slice.len() as f32).sqrt();
            vad.slices.push_back(((i as u64 + 1) * SLICE_MS, level));
        }
        assert_eq!(vad.last_sound(400), ended);
        // Loud only further back than it looks: as far back as it looks.
        assert_eq!(vad.last_sound(800), 800 - LOOK_BACK_MS);
        // Never loud: where Silero let go.
        vad.slices.retain(|(end, _)| *end > 400);
        assert_eq!(vad.last_sound(800), 800);
    }
}
