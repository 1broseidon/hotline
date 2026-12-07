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
//! client reads changes. It never holds more than [`CAP`] bytes: a line that
//! would take it past moves it aside first, keeping one previous file as
//! `rounds.jsonl.1`. Every [`Log`] of one path in the process shares one
//! writer, so lines never interleave and two rotations never race; a second
//! process writing the same file is not guarded. On Unix the file is the
//! owner's alone (0600, put right on a file found otherwise), and `logs/`,
//! when this is what makes it, too (0700).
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
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

/// The most the file holds: some tens of thousands of rounds, which is
/// weeks of a busy desk.
pub(crate) const CAP: u64 = 5 * 1024 * 1024;

/// Where one teammate's rounds are written.
pub(crate) struct Log {
    path: PathBuf,
    persona: String,
    /// The one writer of `path` in this process, shared by every teammate's
    /// log there: lines never interleave and a rotation never loses one.
    writing: Arc<Mutex<()>>,
}

/// The writer of `path`, the same for every [`Log`] of it.
fn writer(path: &Path) -> Arc<Mutex<()>> {
    static WRITERS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
        LazyLock::new(Mutex::default);
    WRITERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(path.to_path_buf())
        .or_default()
        .clone()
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
            writing: writer(&path),
            path,
            persona: persona.into(),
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
        // A line the file could never hold is refused whole, not written
        // past the cap.
        if line.len() as u64 > CAP {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("a line of {} bytes is larger than the log", line.len()),
            ));
        }
        if let Some(parent) = self.path.parent()
            && !parent.is_dir()
        {
            let mut folder = std::fs::DirBuilder::new();
            folder.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
            folder.create(parent)?;
        }
        // A file found readable by others is put right before anything
        // else, so it is not moved aside to `.1` as it was.
        #[cfg(unix)]
        if let Ok(seen) = std::fs::symlink_metadata(&self.path) {
            use std::os::unix::fs::PermissionsExt;
            if seen.is_file() && seen.permissions().mode() & 0o777 != 0o600 {
                std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))?;
            }
        }
        if std::fs::metadata(&self.path).is_ok_and(|seen| seen.len() + line.len() as u64 > CAP) {
            let mut previous = self.path.clone().into_os_string();
            previous.push(".1");
            std::fs::rename(&self.path, previous)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&self.path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if file.metadata()?.permissions().mode() & 0o777 != 0o600 {
                file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            }
        }
        file.write_all(line.as_bytes())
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

    fn round(turn: &str) -> Round<'_> {
        Round {
            conversation: "c",
            route: "c",
            turn,
            round: 0,
            model: "m/m",
            tokens: &TOKENS,
            sent: None,
        }
    }

    const TOKENS: Tokens = Tokens {
        input: 1,
        output: 7,
        total: 8,
        cache_read: 0,
        cache_write: 0,
        reported: true,
    };

    #[test]
    fn a_full_file_is_moved_aside_and_one_previous_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rounds.jsonl");
        std::fs::write(&path, vec![b'x'; CAP as usize]).unwrap();
        let log = Log::new(path.clone(), "ada");
        log.write(&round("t"));
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);
        assert_eq!(
            std::fs::metadata(dir.path().join("rounds.jsonl.1"))
                .unwrap()
                .len(),
            CAP
        );
    }

    /// The cap is a cap: a line that would take the file past it moves the
    /// file aside first, so neither file ever holds more.
    #[test]
    fn the_file_never_grows_past_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rounds.jsonl");
        std::fs::write(&path, vec![b'x'; CAP as usize - 10]).unwrap();
        Log::new(path.clone(), "ada").write(&round("t"));
        assert!(std::fs::metadata(&path).unwrap().len() <= CAP);
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1);
        assert_eq!(
            std::fs::metadata(dir.path().join("rounds.jsonl.1"))
                .unwrap()
                .len(),
            CAP - 10
        );
    }

    /// Every teammate's log at one path shares one writer: two of them
    /// writing at once across a rotation lose no line and mix none.
    #[test]
    fn two_logs_at_one_path_share_one_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rounds.jsonl");
        let (ada, bea) = (Log::new(path.clone(), "ada"), Log::new(path.clone(), "bea"));
        assert!(Arc::ptr_eq(&ada.writing, &bea.writing));
        // A file a few lines short of the cap, so the writers below rotate it
        // while both are writing.
        let filler = format!("{}\n", json!({"filler": "x".repeat(200)}));
        let lines = (CAP as usize - 2_000) / filler.len();
        std::fs::write(&path, filler.repeat(lines)).unwrap();
        let per_writer = 200;
        std::thread::scope(|scope| {
            for log in [&ada, &bea] {
                scope.spawn(move || {
                    for _ in 0..per_writer {
                        log.write(&round("t"));
                    }
                });
            }
        });
        let mut written = 0;
        for file in [path, dir.path().join("rounds.jsonl.1")] {
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(text.len() as u64 <= CAP);
            for line in text.lines() {
                let line: serde_json::Value = serde_json::from_str(line).unwrap();
                written += usize::from(line.get("turn").is_some());
            }
        }
        assert_eq!(written, 2 * per_writer, "no line lost across the rotation");
    }

    /// On Unix the file is the owner's alone, even one found otherwise, and
    /// `logs/` is too when the log is what makes it.
    #[cfg(unix)]
    #[test]
    fn the_file_and_a_folder_it_makes_are_the_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        let path = logs.join("rounds.jsonl");
        Log::new(path.clone(), "ada").write(&round("t"));
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&logs), 0o700);
        assert_eq!(mode(&path), 0o600);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        Log::new(path.clone(), "ada").write(&round("t"));
        assert_eq!(mode(&path), 0o600);
    }

    /// A full file found readable by others is put right before it is moved
    /// aside, so `rounds.jsonl.1` is the owner's alone too.
    #[cfg(unix)]
    #[test]
    fn a_permissive_full_file_is_put_right_before_it_is_moved_aside() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rounds.jsonl");
        std::fs::write(&path, vec![b'x'; CAP as usize]).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        Log::new(path, "ada").write(&round("t"));
        let previous = dir.path().join("rounds.jsonl.1");
        assert_eq!(std::fs::metadata(&previous).unwrap().len(), CAP);
        assert_eq!(
            std::fs::metadata(&previous).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    /// A single record larger than the cap is refused whole: nothing is
    /// written, and the file is not moved aside for it.
    #[test]
    fn a_record_larger_than_the_cap_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rounds.jsonl");
        let log = Log::new(path.clone(), "ada");
        log.write(&round("t"));
        let before = std::fs::read(&path).unwrap();
        let huge = "m".repeat(CAP as usize);
        log.write(&Round {
            model: &huge,
            ..round("t")
        });
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(!dir.path().join("rounds.jsonl.1").exists());
    }
}
