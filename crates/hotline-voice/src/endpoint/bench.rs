//! The endpoint bench's clips, replayed through Silero and the endpointer:
//! the same 96 clips, truth and simulated drafts as
//! `~/Projects/scratch/voice-local/tts-endpoint/scripts/endpoint_eval.py`,
//! so its table and this one compare row for row. Opt-in: it needs the
//! clips, at `HOTLINE_ENDPOINT_CLIPS` (the `clips` directory).

use super::*;
use crate::vad::{FRAME_SAMPLES, Vad, Voice};
use std::collections::BTreeMap;
use std::path::PathBuf;

struct Clip {
    pause: Option<u64>,
    end: u64,
    /// When each simulated draft begins, and its words: the recognizer's
    /// words so far from the start of each hesitation, the whole sentence
    /// once the speech has ended (as the Python bench drafts them).
    drafts: Vec<(u64, String)>,
    full: String,
}

fn clips(dir: &std::path::Path) -> BTreeMap<String, Clip> {
    let truth: serde_json::Value = serde_json::from_slice(
        &std::fs::read(dir.join("truth.json")).expect("truth.json beside the clips"),
    )
    .expect("truth.json is JSON");
    let silence = regex::Regex::new(r"\s*\[\[slnc \d+\]\]\s*").expect("a regex");
    let mut clips = BTreeMap::new();
    for (key, clip) in truth.as_object().expect("a map of clips") {
        let text = clip["text"].as_str().expect("text");
        let pieces: Vec<&str> = silence.split(text).collect();
        let mut gaps: Vec<(u64, u64)> = clip["gaps_ms"]
            .as_array()
            .expect("gaps")
            .iter()
            .map(|gap| (gap[0].as_u64().expect("ms"), gap[1].as_u64().expect("ms")))
            .collect();
        // The hesitations are the longest gaps, one per pause in the text.
        gaps.sort_by_key(|(from, to)| to - from);
        let mut big: Vec<(u64, u64)> = gaps.iter().rev().take(pieces.len() - 1).copied().collect();
        big.sort_unstable();
        let drafts = big
            .iter()
            .enumerate()
            .map(|(i, (from, _))| (*from, pieces[..=i].join(" ")))
            .collect();
        clips.insert(
            key.clone(),
            Clip {
                pause: clip["pause"].as_u64(),
                end: clip["speech_end_ms"].as_u64().expect("end"),
                drafts,
                full: pieces.join(" "),
            },
        );
    }
    clips
}

/// What became of one clip: the commit's time, and its provisional marks.
struct Run {
    commit: Option<Mark>,
    /// Every pause in the speech as the endpointer measures it: from the
    /// last sound before it to the voice after it, with when it began.
    pauses: Vec<(u64, u64)>,
    provisional: Vec<Mark>,
    resumed: usize,
}

/// Silero on the clip, frame by frame, and the endpointer on its verdicts.
/// `refined`: silence counts from the last sound in Silero's run, as the
/// desk does; otherwise from where Silero let go.
fn replay(samples: &[f32], clip: &Clip, refined: bool, root: &std::path::Path) -> Run {
    let mut vad = Vad::new(root).expect("Silero loads");
    let mut e = Endpointer::new(Mode::Call { english: true });
    let mut run = Run {
        commit: None,
        pauses: Vec::new(),
        provisional: Vec::new(),
        resumed: 0,
    };
    let mut ended = None;
    for frame in samples.chunks(FRAME_SAMPLES) {
        let mut marks = Vec::new();
        vad.push(frame, |now, change| {
            match change {
                Some(Voice::Began { at }) => {
                    if let Some(last) = ended.take() {
                        run.pauses.push((last, at.saturating_sub(last)));
                    }
                    e.voice_on(at);
                }
                Some(Voice::Ended { at, released }) => {
                    let at = if refined { at } else { released };
                    ended = Some(at);
                    marks.extend(e.voice_off(at));
                }
                None => {}
            }
            let draft = if now >= clip.end {
                clip.full.as_str()
            } else {
                clip.drafts
                    .iter()
                    .rev()
                    .find(|(from, _)| now >= *from)
                    .map_or("", |(_, words)| words.as_str())
            };
            e.words(draft);
            marks.extend(e.tick(now));
        });
        for mark in marks {
            match mark.kind {
                MarkKind::Provisional => run.provisional.push(mark),
                MarkKind::Resumed => run.resumed += 1,
                MarkKind::Commit { .. } if run.commit.is_none() => run.commit = Some(mark),
                // After its commit the clip is only heard for its pauses.
                _ => {}
            }
        }
    }
    run
}

fn percentile(values: &mut [i64], p: f64) -> i64 {
    values.sort_unstable();
    if values.is_empty() {
        return 0;
    }
    // numpy's linear interpolation, as the Python bench reports.
    let rank = p / 100.0 * (values.len() - 1) as f64;
    let low = rank.floor() as usize;
    let high = rank.ceil() as usize;
    let weight = rank - low as f64;
    (values[low] as f64 * (1.0 - weight) + values[high] as f64 * weight).round() as i64
}

#[test]
#[ignore = "needs the endpoint bench's clips at HOTLINE_ENDPOINT_CLIPS"]
fn the_bench_clips_replayed_through_silero_and_the_endpointer() {
    let dir = PathBuf::from(
        std::env::var("HOTLINE_ENDPOINT_CLIPS").expect("HOTLINE_ENDPOINT_CLIPS names the clips"),
    );
    let clips = clips(&dir);
    let root = tempfile::tempdir().expect("a scratch speech root");
    assert_eq!(clips.len(), 96, "the bench's 96 clips");
    println!(
        "| method | false cut-offs (all 96) | cut on 400/800/1200 ms pauses (24 each) | cut on finished (24) | latency median / p90 ms (finished) | latency median ms (hesitant, kept whole) | commit mark median / p90 ms (finished) | provisional median ms after speech end (finished) | resumed |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    for (name, refined) in [
        ("Silero (last sound) + rule 200/550/1200", true),
        ("Silero (as it lets go) + rule 200/550/1200", false),
    ] {
        let mut cut = Vec::new();
        let mut per_pause = BTreeMap::new();
        let mut finished_latency = Vec::new();
        let mut finished_mark = Vec::new();
        let mut hesitant_latency = Vec::new();
        let mut provisional = Vec::new();
        let mut resumed = 0;
        let mut missed = 0;
        let mut longest_pause = Vec::new();
        for (key, clip) in &clips {
            let raw = std::fs::read(dir.join(format!("{key}.raw"))).expect("the clip");
            let samples: Vec<f32> = raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            let run = replay(&samples, clip, refined, root.path());
            resumed += run.resumed;
            if clip.pause.is_some() {
                longest_pause.push(
                    run.pauses
                        .iter()
                        .filter(|(from, _)| *from < clip.end)
                        .map(|(_, length)| *length)
                        .max()
                        .unwrap_or(0),
                );
            }
            let Some(commit) = run.commit else {
                missed += 1;
                continue;
            };
            let latency = commit.at as i64 - clip.end as i64;
            if latency < 0 {
                cut.push(key.clone());
                *per_pause.entry(clip.pause.unwrap_or(0)).or_insert(0) += 1;
            } else if clip.pause.is_none() {
                finished_latency.push(latency);
                finished_mark.push(commit.silence_ms() as i64);
                provisional.extend(
                    run.provisional
                        .iter()
                        .filter(|mark| mark.at >= clip.end)
                        .map(|mark| mark.at as i64 - clip.end as i64),
                );
            } else {
                hesitant_latency.push(latency);
            }
        }
        let count = |pause| per_pause.get(&pause).copied().unwrap_or(0);
        println!(
            "| {name} | {}/96 | {}/{}/{} | {} | {} / {} | {} | {} / {} | {} | {resumed} |{}",
            cut.len(),
            count(400),
            count(800),
            count(1200),
            count(0),
            percentile(&mut finished_latency.clone(), 50.0),
            percentile(&mut finished_latency, 90.0),
            percentile(&mut hesitant_latency, 50.0),
            percentile(&mut finished_mark.clone(), 50.0),
            percentile(&mut finished_mark, 90.0),
            percentile(&mut provisional, 50.0),
            if missed > 0 {
                format!(" missed {missed}")
            } else {
                String::new()
            },
        );
        println!("cut: {cut:?}");
        // Every hesitant draft is unfinished, so a hesitant clip is cut at
        // an unfinished window W exactly when one of its pauses reaches W.
        let at = |window: u64| longest_pause.iter().filter(|p| **p >= window).count();
        println!(
            "hesitant clips cut at an unfinished window of 1000/1200/1300/1400/1500 ms: {}/{}/{}/{}/{}",
            at(1000),
            at(1200),
            at(1300),
            at(1400),
            at(1500)
        );
    }
}

/// What a draft costs at the provisional mark on the desk's default model,
/// Parakeet v3, at a few turn lengths: the bench's clips laid end to end.
/// Opt-in: it needs a speech root with the model installed, at
/// `HOTLINE_SPEECH_ROOT`, and the clips.
#[tokio::test]
#[ignore = "needs HOTLINE_SPEECH_ROOT with parakeet-tdt-0.6b-v3, and HOTLINE_ENDPOINT_CLIPS"]
async fn a_draft_on_parakeet_v3_at_several_turn_lengths() {
    use crate::speech::Speech;
    let root = PathBuf::from(std::env::var("HOTLINE_SPEECH_ROOT").expect("a speech root"));
    let dir = PathBuf::from(std::env::var("HOTLINE_ENDPOINT_CLIPS").expect("the clips"));
    let model = crate::speech::local::chosen(&root, Some("parakeet-tdt-0.6b-v3"))
        .expect("Parakeet v3 installed under the root");
    let ears = crate::speech::local::Local::new(model);
    let pcm = |keys: &[&str]| -> Vec<u8> {
        keys.iter()
            .flat_map(|key| {
                let raw = std::fs::read(dir.join(format!("{key}.raw"))).expect("the clip");
                let samples: Vec<f32> = raw
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect();
                // The speech, not the bench's three seconds of tail.
                let end = samples.len().saturating_sub(2_800 * 16);
                samples[..end]
                    .iter()
                    .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes())
                    .collect::<Vec<u8>>()
            })
            .collect()
    };
    // Loaded once, as a call loads it at its start.
    ears.draft(pcm(&["Daniel-fin2"]), None).await;
    for keys in [
        &["Daniel-fin2"][..],
        &["Karen-fin0"],
        &["Samantha-hes4-p400"],
        &["Daniel-hes2-p800", "Karen-hes5-p400"],
        &["Daniel-hes2-p800", "Karen-hes5-p400", "Samantha-hes6-p800"],
    ] {
        let audio = pcm(keys);
        let seconds = audio.len() as f64 / 32_000.0;
        let mut costs = Vec::new();
        let mut words = None;
        for _ in 0..5 {
            let started = std::time::Instant::now();
            words = ears.draft(audio.clone(), None).await;
            costs.push(started.elapsed().as_millis() as i64);
        }
        let words = words.unwrap_or_default();
        println!(
            "{seconds:.1}s of turn: draft {} ms median ({costs:?}), english={} finished={} {words:?}",
            percentile(&mut costs, 50.0),
            reads_english(&words),
            looks_complete(&words),
        );
    }
}

/// One-word answers ("Yes.", "No.", "Okay.", "Stop.", "Yep.", "Nope."),
/// rendered with macOS `say` and trimmed to their sound, heard by Parakeet
/// v3 and Parakeet English with the silence a turn has around them: none,
/// a draft's (400 ms of onset audio before, 200 ms after), a commit's (400
/// before, 600 after) and a second on each side. Opt-in: the `.pcm` clips
/// at `HOTLINE_SHORT_ANSWERS` and the models under `HOTLINE_SPEECH_ROOT`.
#[tokio::test]
#[ignore = "needs HOTLINE_SPEECH_ROOT with both Parakeets, and HOTLINE_SHORT_ANSWERS"]
async fn one_word_answers_on_both_parakeets() {
    use crate::speech::Speech;
    let root = PathBuf::from(std::env::var("HOTLINE_SPEECH_ROOT").expect("a speech root"));
    let dir = PathBuf::from(std::env::var("HOTLINE_SHORT_ANSWERS").expect("the clips"));
    let mut clips: Vec<(String, Vec<u8>)> = std::fs::read_dir(&dir)
        .expect("the clips")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "pcm"))
        .map(|entry| {
            let name = entry
                .path()
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .to_string();
            // About -24 dBFS, as the bench's clips are.
            let pcm: Vec<u8> = std::fs::read(entry.path())
                .unwrap()
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|b| (i16::from_le_bytes(*b) / 3).to_le_bytes())
                .collect();
            (name, pcm)
        })
        .collect();
    clips.sort();
    for id in ["parakeet-tdt-0.6b-v3", "parakeet-tdt-110m-en"] {
        let model = crate::speech::local::chosen(&root, Some(id)).expect("installed");
        let ears = crate::speech::local::Local::new(model);
        for (before, after) in [(0usize, 0usize), (400, 200), (400, 600), (1000, 1000)] {
            let mut heard = 0;
            let mut said = Vec::new();
            for (name, pcm) in &clips {
                let mut audio = vec![0u8; before * 32];
                audio.extend(pcm);
                audio.extend(vec![0u8; after * 32]);
                let words = ears.draft(audio, None).await.unwrap_or_default();
                let wanted = name.rsplit('-').next().unwrap().to_lowercase();
                if words.to_lowercase().contains(&wanted) {
                    heard += 1;
                } else {
                    said.push(format!("{name}={words:?}"));
                }
            }
            println!(
                "{id} with {before} ms before, {after} ms after: {heard}/{} heard; missed {said:?}",
                clips.len()
            );
        }
    }
}
