use super::*;
use std::future::ready;

const ASK: &str = "What changed in the last build?";
const REQUEST: &str = "Could you read the build log?";
const TELL: &str = "The build passed after lunch.";

fn fake_clip(words: &str, seed: u64) -> Clip {
    let line = LINES
        .iter()
        .position(|(_, _, line)| *line == words)
        .unwrap();
    let level = i16::try_from(line as u64 * 1_000 + seed).unwrap();
    Clip {
        mime: "audio/wav".into(),
        bytes: wav::pcm16_wav(&level.to_le_bytes(), RATE),
    }
}

fn fake_bank() -> AckBank {
    let takes = LINES
        .iter()
        .enumerate()
        .flat_map(|(line, (_, tag, words))| {
            seeds_for(*tag)
                .into_iter()
                .enumerate()
                .map(move |(take, seed)| Ack::new(line, take, fake_clip(words, seed)).unwrap())
        })
        .collect();
    AckBank { takes }
}

#[test]
fn a_greeting_gets_no_ack() {
    let bank = fake_bank();
    let history = AckHistory::seeded(0);
    for greeting in [
        "Hello, it's good to hear you.",
        "GOOD MORNING, nice to see you.",
        "How have you been?",
        "Nice to meet you, Fritz.",
        "Hey, how are you?",
        "Hi, nice to meet you.",
    ] {
        assert_eq!(
            bank.choose(Cover, greeting, false, &history),
            None,
            "{greeting}"
        );
    }
}

#[test]
fn under_four_words_gets_no_ack() {
    let bank = fake_bank();
    let history = AckHistory::seeded(0);
    for text in [
        "",
        "Yeah.",
        "It's all done.",
        "Mm-hm that's right! …",
        "So what changed",
    ] {
        assert_eq!(bank.choose(Cover, text, false, &history), None, "{text}");
    }
    assert!(
        bank.choose(Cover, "It's all done now.", false, &history)
            .is_some()
    );
}

#[test]
fn an_answer_to_the_teammates_question_gets_no_ack() {
    let bank = fake_bank();
    let history = AckHistory::seeded(0);
    assert!(bank.choose(Cover, TELL, false, &history).is_some());
    assert_eq!(bank.choose(Cover, TELL, true, &history), None);
}

#[test]
fn choosing_from_transcript_shape_does_not_advance_history() {
    let bank = fake_bank();
    let history = AckHistory::seeded(0);
    for (text, kind) in [
        (ASK, Question),
        ("where is the build log", Question),
        ("The build is passing now?", Question),
        (REQUEST, Request),
        ("check the last windows build", Request),
        (TELL, Statement),
    ] {
        let picked = bank.choose(Cover, text, false, &history).unwrap();
        assert_eq!(LINES[picked.line].0, Some(kind), "{text}");
        assert_eq!(LINES[picked.line].2, picked.words);
        assert_eq!(
            *picked.audio,
            fake_clip(picked.words, seeds_for(LINES[picked.line].1)[picked.take])
        );
        assert_eq!(bank.choose(Cover, text, false, &history), Some(picked));
    }
}

#[test]
fn a_greeting_prefix_does_not_hide_a_request_or_question() {
    assert_eq!(classify("Hey, can you check the build log?"), Some(Request));
    assert_eq!(classify("HI, what did you find"), Some(Question));
    assert_eq!(classify("Hey, well what went wrong?"), Some(Question));
}

#[test]
fn a_filler_does_not_hide_the_shape() {
    assert_eq!(classify("So what changed"), Some(Question));
    assert_eq!(classify("Well is it still running"), Some(Question));
    assert_eq!(classify("Okay, check the last build"), Some(Request));
    assert_eq!(classify("And the build passed earlier"), Some(Statement));
}

#[test]
fn a_call_seed_rotates_the_first_line_and_take() {
    let bank = fake_bank();
    let first = |seed| {
        let history = AckHistory::seeded(seed);
        [
            bank.choose(Cover, REQUEST, false, &history).unwrap(),
            bank.choose_checking(&history).unwrap(),
            bank.choose_taking_it(&history).unwrap(),
        ]
    };
    let baseline = first(0);
    let other_take = first(1);
    let other_line = first(TAKES);
    assert_eq!(baseline, first(0));
    for (route, ack) in baseline.iter().enumerate() {
        assert_eq!(ack.words, other_take[route].words);
        assert_ne!(ack.audio, other_take[route].audio);
        assert_ne!(ack.words, other_line[route].words);
    }
}

#[test]
fn early_uses_only_takes_that_fit_the_duration_cap() {
    let mut bank = fake_bank();
    let history = AckHistory::seeded(0);
    // One sample over the cap is still too long, even if its whole ms round down.
    let clip = |samples| Clip {
        mime: "audio/wav".into(),
        bytes: wav::pcm16_wav(&vec![7; samples], RATE),
    };
    let over = clip(8_401 * 2);
    for ack in &mut bank.takes {
        if LINES[ack.line].0 == Some(Question) {
            *ack = Ack::new(ack.line, ack.take, over.clone()).unwrap();
        }
    }
    assert_eq!(bank.choose(Early, ASK, false, &history), None);
    let cover = bank.choose(Cover, ASK, false, &history).unwrap();
    assert!(cover.duration > EARLY_MAX);
    bank.takes[cover.line * TAKES + 1] = Ack::new(cover.line, 1, clip(8_400 * 2)).unwrap();
    let early = bank.choose(Early, ASK, false, &history).unwrap();
    assert_eq!(
        (early.words, early.take, early.duration),
        (cover.words, 1, EARLY_MAX)
    );
}

#[test]
fn early_never_claims_the_turn_even_when_only_cover_lines_remain() {
    let bank = fake_bank();
    for (text, allowed) in [
        (ASK, &["Hmm.", "Mm."][..]),
        (REQUEST, &["Okay.", "Right."]),
        (TELL, &["Yeah.", "Uh-huh.", "Mm-hm."]),
    ] {
        let mut history = AckHistory::seeded(0);
        for &words in allowed {
            let early = bank.choose(Early, text, false, &history).unwrap();
            assert_eq!(early.words, words);
            history.record(Some(early));
            history.record(None);
        }
        if allowed.len() == 2 {
            assert_eq!(bank.choose(Early, text, false, &history), None);
        }
        let cover = bank.choose(Cover, text, false, &history).unwrap();
        assert_ne!(LINES[cover.line].1, Backchannel);
    }
}

#[test]
fn the_turn_after_an_ack_is_quiet_even_for_a_different_shape() {
    let bank = fake_bank();
    let mut history = AckHistory::seeded(0);
    history.record(bank.choose(Cover, ASK, false, &history));
    assert_eq!(bank.choose(Cover, TELL, false, &history), None);
    history.record(None);
    assert!(bank.choose(Cover, TELL, false, &history).is_some());
}

#[test]
fn a_cut_early_ack_blocks_a_second_pause_and_repeats_for_five_turns() {
    let bank = fake_bank();
    let mut history = AckHistory::seeded(0);
    let first = bank.choose(Early, ASK, false, &history).unwrap();
    history.heard(&first);
    assert_eq!(history.turn, 0);
    assert_eq!(bank.choose(Early, TELL, false, &history), None);
    assert_eq!(bank.choose(Cover, ASK, false, &history), None);
    assert_eq!(bank.choose_checking(&history), None);
    assert_eq!(bank.choose_taking_it(&history), None);
    history.record(None); // The final transcript commits without new playback.
    assert_eq!(bank.choose(Early, ASK, false, &history), None);
    history.record(None);
    let other = bank.choose(Early, ASK, false, &history).unwrap();
    assert_ne!(other.words, first.words);
    history.record(Some(other));
    history.record(None);
    // Both early question lines have played, on turn indices 0 and 2.
    for _ in 0..2 {
        assert_eq!(bank.choose(Early, ASK, false, &history), None);
        history.record(None);
    }
    let later = bank.choose(Early, ASK, false, &history).unwrap();
    assert_eq!(later.words, first.words);
    assert_ne!(later.audio, first.audio);
}

#[test]
fn a_long_call_acks_only_half_and_rotates_lines_and_takes() {
    let bank = fake_bank();
    for (text, kind) in [(ASK, Question), (REQUEST, Request), (TELL, Statement)] {
        let mut history = AckHistory::seeded(0);
        let mut count = 0;
        let mut last_heard = [None; LINES.len()];
        for turn in 0_u64..200 {
            let picked = bank.choose(Cover, text, false, &history);
            if let Some(ack) = &picked {
                count += 1;
                if let Some((last, take)) = last_heard[ack.line] {
                    assert!(turn - last > REPEAT_WINDOW);
                    assert_ne!(ack.take, take);
                }
                last_heard[ack.line] = Some((turn, ack.take));
            }
            history.record(picked);
        }
        assert_eq!(count, 100, "{text}");
        for ((shape, _, words), last) in LINES.iter().zip(last_heard) {
            assert_eq!(last.is_some(), *shape == Some(kind), "{text}: {words}");
        }
    }
}

#[test]
fn checking_plays_every_other_turn_and_rotates_its_takes() {
    let bank = fake_bank();
    let mut history = AckHistory::seeded(0);
    let mut last_heard = [None; LINES.len()];
    for turn in 0_u64..40 {
        let picked = bank.choose_checking(&history);
        assert_eq!(picked.is_some(), turn.is_multiple_of(2), "turn {turn}");
        if let Some(ack) = picked {
            assert_eq!(LINES[ack.line].1, Checking);
            if let Some((last, take)) = last_heard[ack.line] {
                assert!(turn - last > 5, "repeated {} on turn {turn}", ack.words);
                assert_ne!(ack.take, take);
            }
            last_heard[ack.line] = Some((turn, ack.take));
            assert!(history.mark_played(&ack));
        }
        history.record(None);
    }
    for ((shape, tag, words), last) in LINES.iter().zip(last_heard) {
        assert_eq!(last.is_some(), *tag == Checking, "{words}");
        if *tag == Checking {
            assert_eq!(*shape, (*words != "Let me check.").then_some(Question));
        }
    }
    assert!(LINES.contains(&(None, Checking, "Let me check.")));
}

#[test]
fn taking_it_plays_consecutively_without_repeating_recent_lines() {
    let bank = fake_bank();
    let mut history = AckHistory::seeded(TAKES + 1);
    let mut last_heard = [None; LINES.len()];
    for turn in 0_u64..21 {
        let ack = bank
            .choose_taking_it(&history)
            .unwrap_or_else(|| panic!("missing TakingIt on turn {turn}"));
        let (shape, tag, _) = LINES[ack.line];
        assert_eq!((shape, tag), (None, TakingIt));
        let expected_take = if let Some((last, take)) = last_heard[ack.line] {
            assert!(turn - last > 5, "repeated {} on turn {turn}", ack.words);
            (take + 1) % TAKES
        } else {
            1
        };
        assert_eq!(ack.take, expected_take, "{} on turn {turn}", ack.words);
        last_heard[ack.line] = Some((turn, ack.take));
        assert!(history.mark_played(&ack));
        history.record(None);
    }
    assert_eq!(last_heard.iter().flatten().count(), 7);
}

#[test]
fn cover_and_tool_routes_share_one_slot_and_reject_stale_picks() {
    let bank = fake_bank();
    let choose = |history: &AckHistory| {
        [
            bank.choose(Cover, REQUEST, false, history),
            bank.choose_checking(history),
            bank.choose_taking_it(history),
        ]
    };
    for winner in 0..3 {
        let mut history = AckHistory::seeded(0);
        let selected = choose(&history).map(Option::unwrap);
        assert!(history.mark_played(&selected[winner]));
        assert_eq!(choose(&history), [None, None, None]);
        for (route, stale) in selected.iter().enumerate() {
            assert!(
                !history.mark_played(stale),
                "{} was chosen before playback",
                stale.words
            );
            assert_eq!(
                history.last_heard[stale.line],
                (route == winner).then_some(0)
            );
        }
        assert_eq!(history.turn, 0);
        history.record(None);
        assert_eq!(history.turn, 1);
        assert_eq!(bank.choose(Cover, TELL, false, &history), None);
        assert_eq!(bank.choose_checking(&history), None);
        assert!(bank.choose_taking_it(&history).is_some());
    }
}

#[test]
fn trims_phonons_padding_without_cutting_the_words() {
    let mut samples = vec![[0; 2]; RATE as usize];
    samples[0] = 512_i16.to_le_bytes(); // An isolated tick is not speech.
    samples[2_160] = 128_i16.to_le_bytes(); // A quiet onset at 90 ms.
    samples[2_400..2_880].fill(2_048_i16.to_le_bytes()); // 100–120 ms.
    let clip = Clip {
        mime: "audio/wav".into(),
        bytes: wav::pcm16_wav(samples.as_flattened(), RATE),
    };
    let trimmed = trim_padding(clip).unwrap();
    // Keep the samples from 80 to 200 ms without changing them.
    assert_eq!(
        ack_pcm(&trimmed.bytes).unwrap(),
        samples[1_920..4_800].as_flattened()
    );
    assert_eq!(trimmed.wav_length().unwrap().as_millis(), 120);
}

#[tokio::test]
async fn preparation_renders_all_takes_but_a_cache_hit_does_no_synthesis() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("bank.bin");
    let mut calls = Vec::new();
    AckBank::render_missing(file.clone(), |words, seed| {
        calls.push((words, seed));
        ready(Ok(fake_clip(words, seed)))
    })
    .await
    .unwrap();
    let expected: Vec<_> = LINES
        .into_iter()
        .flat_map(|(_, tag, words)| {
            let seeds = if tag == Backchannel {
                [0, 10]
            } else {
                [42, 137]
            };
            seeds.map(|seed| (words, seed))
        })
        .collect();
    assert_eq!(calls, expected);
    AckBank::render_missing(file.clone(), |_, _| ready(Err(SpeechError::WrongJob)))
        .await
        .unwrap();
    assert_eq!(AckBank::read(&file).unwrap().takes, fake_bank().takes);
}

fn fake_model(root: &Path, weight: u8) -> local::Installed {
    let dir = local::models_dir(root).join("phonon-31m-en");
    std::fs::create_dir_all(&dir).unwrap();
    let filenames = ["config.json", "tokenizer.json", "model.q8.gguf"]
        .map(String::from)
        .into_iter()
        .chain(
            local::VOICES
                .iter()
                .map(|voice| format!("{}.safetensors", voice.name.to_ascii_lowercase())),
        );
    let files: Vec<_> = filenames.map(|name| {
        let byte = [if name == "model.q8.gguf" { weight } else { 0 }];
        std::fs::write(dir.join(&name), byte).unwrap();
        serde_json::json!({"name": name, "bytes": 1, "sha256": hex::encode(Sha256::digest(byte))})
    }).collect();
    std::fs::write(
        dir.join("model.json"),
        serde_json::json!({
            "id": "phonon-31m-en", "name": "Phonon", "engine": "phonon", "files": files,
        })
        .to_string(),
    )
    .unwrap();
    local::installed(root).pop().unwrap()
}

#[tokio::test]
async fn call_warm_only_reads_the_selected_voice_version_and_model_hash() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let model = fake_model(root, 1);
    let id = SpeechId {
        provider_id: local::PROVIDER_ID.into(),
        model_id: model.id.clone(),
        voice: Some("Hadley".into()),
    };
    let original = cache_path(root, &model, "Hadley", BANK_VERSION);
    // The fixture is not a loadable model. A warm miss must not try to render.
    assert!(AckBank::warm(root, &id).await.unwrap().is_none());
    assert!(!original.exists());
    fake_bank().write(&original).unwrap();
    assert_eq!(
        AckBank::warm(root, &id).await.unwrap().unwrap().takes,
        fake_bank().takes
    );
    let other_voice = SpeechId {
        voice: Some("Pippa".into()),
        ..id.clone()
    };
    assert!(AckBank::warm(root, &other_voice).await.unwrap().is_none());
    assert!(AckBank::read(&cache_path(root, &model, "Hadley", BANK_VERSION + 1)).is_none());
    let changed = fake_model(root, 2); // Same model id and weight size, different recorded hash.
    assert_eq!(model.id, changed.id);
    assert!(AckBank::warm(root, &id).await.unwrap().is_none());
    assert_ne!(cache_path(root, &changed, "Hadley", BANK_VERSION), original);
    assert!(original.exists());
}

#[tokio::test]
async fn a_v2_cache_is_a_miss_and_v3_is_rebuilt() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let model = fake_model(root, 1);
    let id = SpeechId {
        provider_id: local::PROVIDER_ID.into(),
        model_id: model.id.clone(),
        voice: Some("Hadley".into()),
    };
    let v2 = cache_path(root, &model, "Hadley", 2);
    let v3 = cache_path(root, &model, "Hadley", 3);
    let bank = fake_bank();
    // An old cache name can still hold readable clips: the disk format is unchanged.
    bank.write(&v2).unwrap();
    let old_bytes = std::fs::read(&v2).unwrap();
    assert!(AckBank::read(&v2).is_some());
    assert!(AckBank::warm(root, &id).await.unwrap().is_none());

    let mut renders = 0;
    AckBank::render_missing(v3, |words, seed| {
        renders += 1;
        ready(Ok(fake_clip(words, seed)))
    })
    .await
    .unwrap();
    assert_eq!(renders, CLIPS);
    assert_eq!(
        AckBank::warm(root, &id).await.unwrap().unwrap().takes,
        bank.takes
    );
    assert_eq!(std::fs::read(&v2).unwrap(), old_bytes);
}

#[tokio::test]
async fn a_truncated_cache_is_rebuilt_whole() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("bank.bin");
    fake_bank().write(&file).unwrap();
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.pop();
    std::fs::write(&file, bytes).unwrap();
    assert!(AckBank::read(&file).is_none());
    AckBank::render_missing(file.clone(), |words, seed| {
        ready(Ok(fake_clip(words, seed)))
    })
    .await
    .unwrap();
    assert_eq!(AckBank::read(&file).unwrap().takes, fake_bank().takes);
}

#[tokio::test]
async fn a_failed_render_leaves_no_partial_bank() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("bank.bin");
    let result = AckBank::render_missing(file.clone(), |words, seed| {
        if seed == seeds_for(Backchannel)[0] {
            ready(Ok(fake_clip(words, seed)))
        } else {
            ready(Err(SpeechError::Cancelled))
        }
    })
    .await;
    assert!(matches!(result, Err(SpeechError::Cancelled)));
    assert!(!file.exists());
}

#[tokio::test]
async fn hosted_and_missing_voices_do_not_warm_a_bank() {
    let root = tempfile::tempdir().unwrap();
    for provider_id in ["ollama", local::PROVIDER_ID] {
        let id = SpeechId {
            provider_id: provider_id.into(),
            model_id: "phonon-31m-en".into(),
            voice: Some("Hadley".into()),
        };
        let root = root.path().to_path_buf();
        // The production entry point can run in the call's background task.
        assert!(
            tokio::spawn(async move { AckBank::warm(&root, &id).await })
                .await
                .unwrap()
                .unwrap()
                .is_none()
        );
    }
    assert!(!root.path().join("cache").exists());
}
