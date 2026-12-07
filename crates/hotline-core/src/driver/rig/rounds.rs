//! Each finished round's tokens, kept beside the turn's sum.
//!
//! A turn's record on the tape carries what its rounds used, summed
//! ([`crate::pricing::Tokens::token_usage`]); which round of a long turn
//! missed the prompt cache is not in it. Every round that reported its usage
//! is written here as one JSON line, so a script can take a turn apart:
//! group the lines by `turn`, and the sum of a group is the turn's record.
//!
//! The file is the desk's own and never travels: it lives under `logs/`
//! ([`crate::paths::rounds_log`]), which a backup leaves out, and nothing a
//! client reads changes. It is held to [`CAP`] bytes, keeping one previous
//! file as `rounds.jsonl.1`, as the app's own log is.
//!
//! A line: `ts` (milliseconds), `persona`, `conversation` (the session's
//! own key), `route` (the `session-id` its requests carried: the session's
//! own key, or for a helper its parent's), `turn` (an id minted for the
//! turn), `round` (from 0,
//! counting only rounds that finished), `model`, `input`, `cached`, `output`,
//! `total`, and `sent`: how the ChatGPT transport sent it (`http`,
//! `websocket full`, `websocket incremental`), absent for other providers.

use crate::pricing::Tokens;
use serde_json::json;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

/// How large the file may grow before it is moved aside: some tens of
/// thousands of rounds, which is weeks of a busy desk.
pub(crate) const CAP: u64 = 5 * 1024 * 1024;

/// Where one teammate's rounds are written.
pub(crate) struct Log {
    path: PathBuf,
    persona: String,
    /// One writer at a time, so two sessions' lines never interleave and a
    /// rotation never loses a line.
    writing: Mutex<()>,
}

/// One finished round, as [`Log::write`] records it.
pub(crate) struct Round<'a> {
    pub(crate) conversation: &'a str,
    pub(crate) route: &'a str,
    pub(crate) turn: &'a str,
    pub(crate) round: u32,
    pub(crate) model: &'a str,
    pub(crate) tokens: &'a Tokens,
    pub(crate) sent: Option<&'static str>,
}

impl Log {
    pub(crate) fn new(path: PathBuf, persona: impl Into<String>) -> Self {
        Self {
            path,
            persona: persona.into(),
            writing: Mutex::new(()),
        }
    }

    /// Appends `round`. A file that cannot be written loses the line and
    /// nothing else: the round itself went through.
    pub(crate) fn write(&self, round: &Round<'_>) {
        let mut line = json!({
            "ts": chrono::Utc::now().timestamp_millis(),
            "persona": self.persona,
            "conversation": round.conversation,
            "route": round.route,
            "turn": round.turn,
            "round": round.round,
            "model": round.model,
            "input": round.tokens.input,
            "cached": round.tokens.cache_read,
            "output": round.tokens.output,
            "total": round.tokens.total,
        });
        if let Some(sent) = round.sent {
            line["sent"] = json!(sent);
        }
        let _held = self
            .writing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Err(error) = self.append(&format!("{line}\n")) {
            eprintln!(
                "[rounds] {} could not be written: {error}",
                self.path.display()
            );
        }
    }

    fn append(&self, line: &str) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if std::fs::metadata(&self.path).is_ok_and(|seen| seen.len() >= CAP) {
            let mut previous = self.path.clone().into_os_string();
            previous.push(".1");
            std::fs::rename(&self.path, previous)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&self.path)?.write_all(line.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(input: u64, cached: u64) -> Tokens {
        Tokens {
            input,
            output: 7,
            total: input + 7,
            cache_read: cached,
            cache_write: 0,
            reported: true,
        }
    }

    #[test]
    fn each_round_is_one_line_a_script_can_group_by_turn() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("rounds.jsonl");
        let log = Log::new(path.clone(), "ada");
        for (round, cached) in [(0, 0), (1, 900)] {
            log.write(&Round {
                conversation: "conv-1",
                route: "conv-1",
                turn: "turn-1",
                round,
                model: "openai-codex/gpt-test",
                tokens: &tokens(1000, cached),
                sent: Some("http"),
            });
        }
        log.write(&Round {
            conversation: "conv-1",
            route: "parent-1",
            turn: "turn-2",
            round: 0,
            model: "anthropic/claude-test",
            tokens: &tokens(10, 0),
            sent: None,
        });
        let lines: Vec<serde_json::Value> = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1]["turn"], "turn-1");
        assert_eq!(lines[1]["round"], 1);
        assert_eq!(lines[1]["input"], 1000);
        assert_eq!(lines[1]["cached"], 900);
        assert_eq!(lines[1]["output"], 7);
        assert_eq!(lines[1]["persona"], "ada");
        assert_eq!(lines[1]["conversation"], "conv-1");
        assert_eq!(lines[1]["sent"], "http");
        assert!(lines[2].get("sent").is_none());
        assert!(lines[0]["ts"].as_i64().unwrap() > 0);
    }

    #[test]
    fn a_full_file_is_moved_aside_and_one_previous_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rounds.jsonl");
        std::fs::write(&path, vec![b'x'; CAP as usize]).unwrap();
        let log = Log::new(path.clone(), "ada");
        log.write(&Round {
            conversation: "c",
            route: "c",
            turn: "t",
            round: 0,
            model: "m/m",
            tokens: &tokens(1, 0),
            sent: None,
        });
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);
        assert_eq!(
            std::fs::metadata(dir.path().join("rounds.jsonl.1"))
                .unwrap()
                .len(),
            CAP
        );
    }
}
