//! The model's speech as the call's WebRTC track carries it, played the way
//! the Codex app plays a call (`voice-host/src/playout.rs`): Opus over RTP,
//! put back in order by a small jitter buffer, decoded with packet-loss
//! concealment and no in-band FEC, and handed on in steady pieces. Codex
//! never plays the sideband's `output_audio.delta` copy of the speech (its
//! TUI drops it), and that copy arrives in late 200 ms lumps (task-592), so
//! here it is only the fallback for a call whose track never delivers.
//!
//! [`Output`] decides which source the call's [`RealtimeEvent::Audio`] comes
//! from and keeps the order the caller relies on: a reply's speech before
//! its end, and nothing of the sideband's speech once the track speaks.

use super::{Arrival, Heard, RATE, SILENT_PEAK, log_name};
use crate::realtime::RealtimeEvent;
use bytes::Bytes;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::time::Instant;

/// One decoded frame as the track sends them: 20 ms at the call's rate.
pub(super) const FRAME_SAMPLES: usize = RATE as usize / 50;
/// The longest Opus packet: 120 ms.
const MAX_PACKET_SAMPLES: usize = RATE as usize * 120 / 1000;
/// How long a later packet waits for a missing one before the missing one
/// is concealed.
pub(super) const REORDER_WAIT: Duration = Duration::from_millis(40);
/// A packet this far ahead of the next one to play, or further behind it
/// than [`MAX_BEHIND`], starts the stream afresh: the sender restarted.
const MAX_AHEAD: u16 = 50;
const MAX_BEHIND: u16 = 100;
/// The most missing packets concealed in a row, 100 ms; past it, a gap is
/// a gap rather than invented sound.
const MAX_CONCEALED: u32 = 5;
/// Track speech goes to the window in pieces of up to 60 ms, fewer and
/// steadier than one per packet...
pub(super) const BATCH_SAMPLES: usize = FRAME_SAMPLES * 3;
/// ...and a piece waits at most this long to fill.
pub(super) const BATCH_WAIT: Duration = Duration::from_millis(50);
/// How long the track has, from the start of a call, to deliver its first
/// packet before the sideband's speech is played instead.
pub(super) const TRACK_WAIT: Duration = Duration::from_secs(3);
/// Once the sideband ends a reply, its speech on the track, which comes in
/// real time, is over when the track has been quiet this long...
pub(super) const TAIL_QUIET: Duration = Duration::from_millis(500);
/// ...or this long after the reply ended, at most.
pub(super) const TAIL_MAX: Duration = Duration::from_secs(10);
/// The environment variable naming a directory to write each call's track
/// and sideband speech to, as WAV, for comparing the two.
pub(super) const DUMP_VAR: &str = "HOTLINE_VOICE_DUMP";

/// One RTP packet off the remote track, stamped when it reached the desk.
pub(super) struct Rtp {
    pub(super) sequence: u16,
    pub(super) payload: Bytes,
    pub(super) at: Instant,
}

/// What the track's reader hands the driver.
pub(super) enum FromTrack {
    /// The track opened, with its negotiated codec as the log reads it.
    Opened(String),
    Packet(Rtp),
}

/// The negotiated codec of the remote track as one log phrase, every part
/// of it the server chose reduced to plain characters.
pub(super) fn codec_line(codec: Option<&rtc::rtp_transceiver::rtp_sender::RTCRtpCodec>) -> String {
    let Some(codec) = codec else {
        return "codec unknown".into();
    };
    format!(
        "{} {} Hz {} ch fmtp {}",
        sdp_token(&codec.mime_type),
        codec.clock_rate,
        codec.channels,
        sdp_token(&codec.sdp_fmtp_line),
    )
}

/// A value out of an SDP as the log takes it: as given when it is short and
/// plain, else a marker.
pub(super) fn sdp_token(value: &str) -> String {
    let plain = !value.is_empty()
        && value.len() <= 96
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/=;._-:".contains(&byte));
    if plain {
        value.to_string()
    } else if value.is_empty() {
        "none".to_string()
    } else {
        "unrecognised".to_string()
    }
}

/// What an SDP's audio section negotiates, for the log: its direction and
/// each codec with its parameters.
pub(super) fn sdp_audio(sdp: &str) -> String {
    let mut direction = "none";
    let mut codecs = Vec::new();
    let mut fmtp = Vec::new();
    let mut audio = false;
    for line in sdp.lines().map(str::trim_end) {
        if let Some(media) = line.strip_prefix("m=") {
            audio = media.starts_with("audio");
            continue;
        }
        if !audio {
            continue;
        }
        if let Some(found) = ["sendrecv", "sendonly", "recvonly", "inactive"]
            .into_iter()
            .find(|found| line == format!("a={found}"))
        {
            direction = found;
        } else if let Some(map) = line.strip_prefix("a=rtpmap:") {
            codecs.push(
                map.split_whitespace()
                    .map(sdp_token)
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        } else if let Some(params) = line.strip_prefix("a=fmtp:") {
            fmtp.push(
                params
                    .split_whitespace()
                    .map(sdp_token)
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
    }
    format!(
        "direction={direction} rtpmap=[{}] fmtp=[{}]",
        codecs.join(", "),
        fmtp.join(", ")
    )
}

/// What the jitter buffer hands on next.
pub(super) enum Slot {
    Packet(Bytes),
    Lost,
}

/// What the track delivered over the call, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Counts {
    pub(super) packets: u32,
    /// Packets given up on: a later one waited [`REORDER_WAIT`] for them.
    pub(super) lost: u32,
    /// Frames made up by the decoder for lost or unreadable packets.
    pub(super) concealed: u32,
    /// Packets that came after their place was given up on.
    pub(super) late: u32,
    /// Packets that came twice.
    pub(super) duplicate: u32,
    /// Packets coded in stereo, which the mono decoder mixes down.
    pub(super) stereo: u32,
}

impl Counts {
    fn since(self, before: Self) -> Self {
        Self {
            packets: self.packets - before.packets,
            lost: self.lost - before.lost,
            concealed: self.concealed - before.concealed,
            late: self.late - before.late,
            duplicate: self.duplicate - before.duplicate,
            stereo: self.stereo - before.stereo,
        }
    }
}

/// Puts the track's packets back in order. A packet in order goes on at
/// once; a missing one holds those after it for [`REORDER_WAIT`] at most,
/// then is given up on. The window's player already starts a reply 80 ms
/// ahead and plays it back to back, so this buffer only reorders.
#[derive(Default)]
pub(super) struct Jitter {
    /// The sequence number of the next packet to hand on.
    next: Option<u16>,
    /// The packets from `next` on, by distance from it; `None` for one not
    /// here yet.
    slots: VecDeque<Option<(Bytes, Instant)>>,
    /// Sequence numbers given up on lately, to tell a late packet from a
    /// repeat.
    given_up: VecDeque<u16>,
    pub(super) counts: Counts,
}

impl Jitter {
    pub(super) fn push(&mut self, rtp: Rtp) {
        self.counts.packets += 1;
        let next = *self.next.get_or_insert(rtp.sequence);
        let mut ahead = rtp.sequence.wrapping_sub(next);
        if ahead >= MAX_AHEAD {
            if next.wrapping_sub(rtp.sequence) <= MAX_BEHIND {
                if self.given_up.contains(&rtp.sequence) {
                    self.counts.late += 1;
                } else {
                    self.counts.duplicate += 1;
                }
                return;
            }
            self.slots.clear();
            self.next = Some(rtp.sequence);
            ahead = 0;
        }
        let ahead = usize::from(ahead);
        if self.slots.len() <= ahead {
            self.slots.resize(ahead + 1, None);
        }
        if self.slots[ahead].is_some() {
            self.counts.duplicate += 1;
            return;
        }
        self.slots[ahead] = Some((rtp.payload, rtp.at));
    }

    /// The next slot, if it is due at `now`: the next packet once it is
    /// here, or the missing one given up on.
    pub(super) fn pop(&mut self, now: Instant) -> Option<Slot> {
        if self.slots.front()?.is_none() {
            if now < self.deadline()? {
                return None;
            }
            self.slots.pop_front();
            if let Some(lost) = self.next {
                self.given_up.push_back(lost);
                if self.given_up.len() > usize::from(MAX_BEHIND) {
                    self.given_up.pop_front();
                }
            }
            self.advance();
            self.counts.lost += 1;
            return Some(Slot::Lost);
        }
        let (payload, _) = self.slots.pop_front().flatten()?;
        self.advance();
        Some(Slot::Packet(payload))
    }

    /// When a missing packet at the front is given up on: [`REORDER_WAIT`]
    /// after the first of those behind it came.
    pub(super) fn deadline(&self) -> Option<Instant> {
        if !matches!(self.slots.front(), Some(None)) {
            return None;
        }
        self.slots
            .iter()
            .flatten()
            .map(|(_, at)| *at)
            .min()
            .map(|at| at + REORDER_WAIT)
    }

    fn advance(&mut self) {
        self.next = self.next.map(|next| next.wrapping_add(1));
    }
}

/// The track's speech: its packets in order, decoded to 24 kHz mono, with
/// each lost or unreadable packet concealed by the decoder as Codex's
/// `opusdec plc=true` does, never left as a gap or zeros.
pub(super) struct Track {
    jitter: Jitter,
    decoder: opus::Decoder,
    /// The samples of the last packet decoded: what a concealed one lasts.
    frame: usize,
    /// Packets concealed in a row.
    concealing: u32,
}

impl Track {
    pub(super) fn new() -> Result<Self, ()> {
        Ok(Self {
            jitter: Jitter::default(),
            // A mono decoder mixes a stereo stream down itself.
            decoder: opus::Decoder::new(RATE, opus::Channels::Mono).map_err(|_| ())?,
            frame: FRAME_SAMPLES,
            concealing: 0,
        })
    }

    pub(super) fn push(&mut self, rtp: Rtp, now: Instant) -> Vec<Vec<i16>> {
        self.jitter.push(rtp);
        self.drain(now)
    }

    /// The frames due at `now`.
    pub(super) fn drain(&mut self, now: Instant) -> Vec<Vec<i16>> {
        let mut frames = Vec::new();
        while let Some(slot) = self.jitter.pop(now) {
            frames.extend(self.decode(slot));
        }
        frames
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.jitter.deadline()
    }

    pub(super) fn counts(&self) -> Counts {
        self.jitter.counts
    }

    fn decode(&mut self, slot: Slot) -> Option<Vec<i16>> {
        let Slot::Packet(payload) = slot else {
            return self.conceal();
        };
        if matches!(
            opus::packet::get_nb_channels(&payload),
            Ok(opus::Channels::Stereo)
        ) {
            self.jitter.counts.stereo += 1;
        }
        let mut pcm = vec![0; MAX_PACKET_SAMPLES];
        match self.decoder.decode(&payload, &mut pcm, false) {
            Ok(samples) if samples > 0 => {
                pcm.truncate(samples);
                self.frame = samples;
                self.concealing = 0;
                Some(pcm)
            }
            _ => self.conceal(),
        }
    }

    fn conceal(&mut self) -> Option<Vec<i16>> {
        if self.concealing >= MAX_CONCEALED {
            return None;
        }
        self.concealing += 1;
        let mut pcm = vec![0; self.frame];
        let samples = self.decoder.decode(&[], &mut pcm, false).ok()?;
        pcm.truncate(samples);
        self.jitter.counts.concealed += 1;
        (!pcm.is_empty()).then_some(pcm)
    }
}

fn quiet(pcm: &[i16]) -> bool {
    pcm.iter()
        .all(|sample| i32::from(*sample).abs() < SILENT_PEAK)
}

fn bytes(pcm: &[i16]) -> Vec<u8> {
    pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect()
}

/// Where the call's speech comes from.
#[derive(Debug, PartialEq)]
pub(super) enum Source {
    /// The track has not delivered yet: sideband speech is held for it.
    Waiting,
    Track,
    /// The track did not deliver in time.
    Sideband,
}

/// The track's speech in the current reply, for the log.
#[derive(Default)]
struct Reply {
    /// Its speech came from the track.
    track: bool,
    frames: u32,
    last: Option<Instant>,
    gap: Duration,
}

/// The call's speech, from whichever source it comes, in the order the
/// caller relies on.
pub(super) struct Output {
    pub(super) heard: Heard,
    track: Option<Track>,
    pub(super) source: Source,
    /// When the track must have delivered by, while waiting for it.
    wait_until: Instant,
    /// Events held while waiting for the track, from the first of the
    /// sideband's speech on: they go once it is known which source speaks.
    held: Option<Vec<RealtimeEvent>>,
    /// The track's codec, as it opened, for the log.
    codec: Option<String>,
    /// The track began after the sideband took over; it takes over at the
    /// end of the reply under way.
    track_ready: bool,
    /// Track speech not yet sent, and since when.
    batch: Vec<i16>,
    batch_since: Option<Instant>,
    last_audible: Option<Instant>,
    /// The end of the reply, held since then while the track still plays
    /// its speech.
    done: Option<Instant>,
    /// Quiet track speech since the reply ended, sent only if more speech
    /// follows it.
    tail: Vec<i16>,
    arrival: Arrival,
    reply: Reply,
    /// The track's counts as the last reply's line left them.
    logged: Counts,
    /// Track frames outside a reply: quiet ones dropped, audible ones kept.
    pub(super) outside: (u32, u32),
    /// Sideband speech chunks dropped because the track speaks.
    dropped: u32,
    /// The first sideband speech chunk has been described in the log.
    noted: bool,
    dump: Option<Dump>,
}

impl Output {
    pub(super) fn new(now: Instant, dump: Option<Dump>) -> Self {
        let track = Track::new().ok();
        let source = if track.is_some() {
            Source::Waiting
        } else {
            eprintln!("[voice] GPT-Live speech source: the sideband (no Opus decoder)");
            Source::Sideband
        };
        Self {
            heard: Heard::default(),
            track,
            source,
            wait_until: now + TRACK_WAIT,
            held: None,
            codec: None,
            track_ready: false,
            batch: Vec::new(),
            batch_since: None,
            last_audible: None,
            done: None,
            tail: Vec::new(),
            arrival: Arrival::default(),
            reply: Reply::default(),
            logged: Counts::default(),
            outside: (0, 0),
            dropped: 0,
            noted: false,
            dump,
        }
    }

    /// The model is in a reply, its speech on the track included.
    pub(super) fn speaking(&self) -> bool {
        self.heard.speaking || self.done.is_some()
    }

    /// The next time [`Output::tick`] has something to do.
    pub(super) fn deadline(&self) -> Option<Instant> {
        let track = self.track.as_ref().and_then(Track::deadline);
        let batch = self.batch_since.map(|since| since + BATCH_WAIT);
        let done = self.done.map(|since| {
            let quiet = self.last_audible.map_or(since, |at| at + TAIL_QUIET);
            quiet.min(since + TAIL_MAX)
        });
        let waiting = (self.source == Source::Waiting).then_some(self.wait_until);
        [track, batch, done, waiting].into_iter().flatten().min()
    }

    /// One sideband event, as the call's events.
    pub(super) fn sideband(
        &mut self,
        event: &Value,
        now: Instant,
    ) -> Result<Vec<RealtimeEvent>, ()> {
        if matches!(
            event["type"].as_str(),
            Some("session.output_audio.delta" | "output_audio.delta")
        ) {
            let pcm = super::audio_delta(event)?;
            self.note(event, pcm.len());
            if let Some(dump) = &mut self.dump {
                dump.sideband.write(&pcm);
            }
            if self.source == Source::Track {
                self.dropped += 1;
                return Ok(Vec::new());
            }
            let events = self.heard.audio(pcm);
            let events = self.pass(events);
            return Ok(self.record(events, now));
        }
        let mut out = Vec::new();
        for event in self.heard.event(event)? {
            out.extend(self.release());
            if matches!(event, RealtimeEvent::ResponseDone) && self.source == Source::Track {
                if self
                    .last_audible
                    .is_some_and(|at| now.saturating_duration_since(at) < TAIL_QUIET)
                {
                    // Its speech is still coming on the track.
                    self.done = Some(now);
                    continue;
                }
                out.extend(self.flush());
            }
            out.push(event);
        }
        out.extend(self.settle(now));
        let out = self.pass(out);
        Ok(self.record(out, now))
    }

    /// What the track's reader handed on, as the call's events.
    pub(super) fn track(&mut self, message: FromTrack, now: Instant) -> Vec<RealtimeEvent> {
        let rtp = match message {
            FromTrack::Opened(codec) => {
                self.codec = Some(codec);
                return Vec::new();
            }
            FromTrack::Packet(rtp) => rtp,
        };
        let mut out = Vec::new();
        match self.source {
            Source::Waiting if self.track.is_some() => {
                let stereo = matches!(
                    opus::packet::get_nb_channels(&rtp.payload),
                    Ok(opus::Channels::Stereo)
                );
                eprintln!(
                    "[voice] GPT-Live speech source: the WebRTC track ({}, its stream {} per the first packet), the sideband's speech dropped",
                    self.codec.as_deref().unwrap_or("codec unknown"),
                    if stereo { "stereo mixed down" } else { "mono" },
                );
                self.source = Source::Track;
                // The sideband's speech held for the track is the same
                // speech: it is never played as well.
                if let Some(held) = self.held.take() {
                    out.extend(
                        held.into_iter()
                            .filter(|event| !matches!(event, RealtimeEvent::Audio(_))),
                    );
                }
            }
            Source::Sideband if !self.track_ready && self.track.is_some() => {
                eprintln!(
                    "[voice] GPT-Live track began after the sideband took over; it takes over between replies"
                );
                self.track_ready = true;
            }
            _ => {}
        }
        let frames = match &mut self.track {
            Some(track) => track.push(rtp, now),
            None => Vec::new(),
        };
        for frame in frames {
            out.extend(self.frame(frame, now));
        }
        out.extend(self.settle(now));
        self.record(out, now)
    }

    /// What is due at `now`: a missing packet concealed, a piece of speech
    /// sent, a reply's end let go, or the sideband taking over.
    pub(super) fn tick(&mut self, now: Instant) -> Vec<RealtimeEvent> {
        let frames = match &mut self.track {
            Some(track) => track.drain(now),
            None => Vec::new(),
        };
        let mut out = Vec::new();
        for frame in frames {
            out.extend(self.frame(frame, now));
        }
        out.extend(self.settle(now));
        self.record(out, now)
    }

    /// The call moved onto a replacement, whose track has `delivered`
    /// already or not: its own decoder, and the replacement's turns.
    pub(super) fn switched(
        &mut self,
        delivered: bool,
        codec: Option<String>,
        now: Instant,
    ) -> Vec<RealtimeEvent> {
        let mut out = self.release();
        out.extend(self.flush());
        out.extend(self.held.take().unwrap_or_default());
        let out = self.record(out, now);
        self.tail.clear();
        self.heard = Heard::default();
        self.track = Track::new().ok();
        self.logged = Counts::default();
        self.codec = codec;
        self.track_ready = false;
        self.wait_until = now + TRACK_WAIT;
        self.source = match (&self.track, delivered) {
            (None, _) => Source::Sideband,
            (Some(_), true) => Source::Track,
            (Some(_), false) => Source::Waiting,
        };
        eprintln!(
            "[voice] GPT-Live replacement call speech source: {}",
            match self.source {
                Source::Track => "the WebRTC track",
                Source::Waiting => "waiting for the WebRTC track",
                Source::Sideband => "the sideband (no Opus decoder)",
            }
        );
        out
    }

    /// Speech on its way to the window, counted for the reply's line.
    fn record(&mut self, events: Vec<RealtimeEvent>, now: Instant) -> Vec<RealtimeEvent> {
        for event in &events {
            if let RealtimeEvent::Audio(pcm) = event {
                self.arrival.chunk(now, pcm.len());
                self.reply.track = self.source == Source::Track;
            }
        }
        events
    }

    /// The log line for the reply that just ended, once the caller has its
    /// end; `None` when it had no speech.
    pub(super) fn reply_line(&mut self) -> Option<String> {
        let line = if self.reply.track {
            self.arrival.first.map(|_| {
                let counts = self
                    .track
                    .as_ref()
                    .map(Track::counts)
                    .unwrap_or_default();
                let reply = counts.since(self.logged);
                self.logged = counts;
                format!(
                    "[voice] GPT-Live reply audio: track, {} ms in {} frames sent as {} chunks, largest gap between frames {} ms, latest {} ms late against a {} ms start; packets {} lost ({} concealed), {} late, {} duplicate, {} stereo; sideband speech {} chunks dropped; outside a reply {} quiet frames dropped, {} audible kept",
                    self.arrival.played.as_millis(),
                    self.reply.frames,
                    self.arrival.chunks,
                    self.reply.gap.as_millis(),
                    self.arrival.late.as_millis(),
                    super::PLAYER_LEAD.as_millis(),
                    reply.lost,
                    reply.concealed,
                    reply.late,
                    reply.duplicate,
                    reply.stereo,
                    self.dropped,
                    self.outside.0,
                    self.outside.1,
                )
            })
        } else {
            self.arrival
                .line(self.heard.outside)
                .map(|line| line.replacen("reply audio: ", "reply audio: sideband, ", 1))
        };
        if line.is_some() {
            self.heard.outside = (0, 0);
            self.outside = (0, 0);
            self.dropped = 0;
        }
        self.arrival = Arrival::default();
        self.reply = Reply::default();
        line
    }

    /// The sideband's first speech chunk described once: the names of its
    /// fields, and the rate its PCM has against the span it says it covers,
    /// when it says (Codex reads none of them and takes 24 kHz mono).
    fn note(&mut self, event: &Value, bytes: usize) {
        if self.noted {
            return;
        }
        self.noted = true;
        let mut fields: Vec<String> = event
            .as_object()
            .into_iter()
            .flatten()
            .map(|(field, _)| log_name(field))
            .collect();
        fields.sort();
        let span = event["end_ms"]
            .as_u64()
            .zip(event["start_ms"].as_u64())
            .map(|(end, start)| end.saturating_sub(start))
            .filter(|span| *span > 0);
        let samples = bytes / 2;
        let rate = span.map_or_else(
            || "no span given".to_string(),
            |span| {
                format!(
                    "{samples} samples over {span} ms, {} Hz",
                    samples as u64 * 1000 / span
                )
            },
        );
        eprintln!(
            "[voice] GPT-Live sideband speech: fields={}; {rate}, read as {RATE} Hz mono PCM16",
            fields.join(",")
        );
    }

    /// Events on their way to the caller: held, while the track has not
    /// delivered, from the sideband's first speech on.
    fn pass(&mut self, events: Vec<RealtimeEvent>) -> Vec<RealtimeEvent> {
        if self.source != Source::Waiting {
            return events;
        }
        let mut out = Vec::new();
        for event in events {
            match &mut self.held {
                Some(held) => held.push(event),
                None if matches!(event, RealtimeEvent::Audio(_)) => self.held = Some(vec![event]),
                None => out.push(event),
            }
        }
        out
    }

    /// One decoded frame of the track.
    fn frame(&mut self, pcm: Vec<i16>, now: Instant) -> Vec<RealtimeEvent> {
        if let Some(dump) = &mut self.dump {
            dump.track.write(&bytes(&pcm));
        }
        if self.source != Source::Track {
            return Vec::new();
        }
        let quiet = quiet(&pcm);
        if !self.speaking() {
            if quiet {
                // The track's sound between replies is not the model
                // speaking.
                self.outside.0 += 1;
                return self.flush();
            }
            self.outside.1 += 1;
        }
        if let Some(last) = self.reply.last {
            self.reply.gap = self.reply.gap.max(now.saturating_duration_since(last));
        }
        self.reply.last = Some(now);
        self.reply.frames += 1;
        if self.done.is_some() && quiet {
            self.tail.extend(pcm);
            return Vec::new();
        }
        if !quiet {
            self.last_audible = Some(now);
            self.batch.append(&mut self.tail);
        }
        self.batch.extend(pcm);
        self.batch_since.get_or_insert(now);
        if self.batch.len() >= BATCH_SAMPLES {
            return self.flush();
        }
        Vec::new()
    }

    /// The track speech not yet sent, as one piece.
    fn flush(&mut self) -> Vec<RealtimeEvent> {
        self.batch_since = None;
        if self.batch.is_empty() {
            return Vec::new();
        }
        vec![RealtimeEvent::Audio(bytes(&std::mem::take(
            &mut self.batch,
        )))]
    }

    /// A reply's held end, after the rest of its speech; its quiet tail is
    /// not sent.
    fn release(&mut self) -> Vec<RealtimeEvent> {
        if self.done.take().is_none() {
            return Vec::new();
        }
        self.tail.clear();
        let mut out = self.flush();
        out.push(RealtimeEvent::ResponseDone);
        out
    }

    /// What is due at `now` besides the track's frames.
    fn settle(&mut self, now: Instant) -> Vec<RealtimeEvent> {
        let mut out = Vec::new();
        if let Some(since) = self.done {
            let quiet = self
                .last_audible
                .is_none_or(|at| now.saturating_duration_since(at) >= TAIL_QUIET);
            if quiet || now.saturating_duration_since(since) >= TAIL_MAX {
                out.extend(self.release());
            }
        }
        if self
            .batch_since
            .is_some_and(|since| now.saturating_duration_since(since) >= BATCH_WAIT)
        {
            out.extend(self.flush());
        }
        if self.source == Source::Waiting && now >= self.wait_until {
            eprintln!(
                "[voice] GPT-Live speech source: the sideband (no RTP on the WebRTC track within {} ms)",
                TRACK_WAIT.as_millis()
            );
            self.source = Source::Sideband;
            out.extend(self.held.take().unwrap_or_default());
        }
        if self.source == Source::Sideband && self.track_ready && !self.speaking() {
            eprintln!("[voice] GPT-Live speech source: the WebRTC track, from this reply on");
            self.source = Source::Track;
        }
        out
    }
}

/// A call's speech written out as it comes, for comparing by ear and by
/// numbers: what the track decoded and what the sideband sent, each a 24 kHz
/// mono PCM16 WAV in the directory [`DUMP_VAR`] names. Off unless it is set.
pub(super) struct Dump {
    pub(super) track: Wav,
    pub(super) sideband: Wav,
}

impl Dump {
    pub(super) fn from_env(session: &str) -> Option<Self> {
        let dir = std::env::var_os(DUMP_VAR).filter(|dir| !dir.is_empty())?;
        match Self::create(Path::new(&dir), session) {
            Ok(dump) => {
                eprintln!(
                    "[voice] GPT-Live writing the call's track and sideband speech to {}",
                    dump.track.path.display()
                );
                Some(dump)
            }
            Err(error) => {
                eprintln!("[voice] GPT-Live could not write the call's speech: {error}");
                None
            }
        }
    }

    pub(super) fn create(dir: &Path, session: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let short: String = session
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(8)
            .collect();
        let path = |which: &str| dir.join(format!("gpt-live-{stamp}-{short}-{which}.wav"));
        Ok(Self {
            track: Wav::create(path("track"))?,
            sideband: Wav::create(path("sideband"))?,
        })
    }
}

/// A WAV written as it comes, its lengths set when it closes.
pub(super) struct Wav {
    pub(super) path: PathBuf,
    file: std::io::BufWriter<std::fs::File>,
    bytes: u32,
}

impl Wav {
    fn create(path: PathBuf) -> std::io::Result<Self> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let mut file = std::io::BufWriter::new(file);
        file.write_all(&crate::speech::wav::pcm16_wav(&[], RATE))?;
        Ok(Self {
            path,
            file,
            bytes: 0,
        })
    }

    pub(super) fn write(&mut self, pcm: &[u8]) {
        let room = (u32::MAX - 36 - self.bytes) as usize;
        let pcm = &pcm[..pcm.len().min(room)];
        if self.file.write_all(pcm).is_ok() {
            self.bytes += pcm.len() as u32;
        }
    }
}

impl Drop for Wav {
    fn drop(&mut self) {
        let bytes = self.bytes;
        let _ = self.file.flush();
        let file = self.file.get_mut();
        let _ = file
            .seek(SeekFrom::Start(4))
            .and_then(|_| file.write_all(&(36 + bytes).to_le_bytes()))
            .and_then(|()| file.seek(SeekFrom::Start(40)))
            .and_then(|_| file.write_all(&bytes.to_le_bytes()));
    }
}
