//! Whether a session already holds its briefing, and when it stops holding
//! it.
//!
//! The briefing rides as an ordinary user message, so two things decide
//! whether the agent still has it. A session reopened on a new process keeps
//! everything it was told, the briefing included; and a compaction summarises
//! the briefing away with the rest of the conversation. Claude's adapter
//! drops it outright (asked on 2026-11-21 for the closing line of the
//! briefing after `/compact`, claude-agent-acp 0.78.0 answered that it was
//! not there). Codex's keeps recent user messages verbatim up to a budget,
//! so a short session's briefing survives, and a long one's, the oldest of
//! them, goes first.
//!
//! What is remembered is a hash of the standing briefing: the text without
//! the parts that describe the moment it was built (the wake block's elapsed
//! time, the seeded transcript). One small file per backend and session,
//! under the data directory's cache. A missing or unreadable file is a
//! briefing not sent; a file that cannot be written costs one extra briefing,
//! never a missing one.

use super::lock;
use crate::paths;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The backends whose compaction Hotline sees, each confirmed on the wire on
/// 2026-11-21 and again on 2026-11-28 (`tests/fixtures/acp/`): a reopened
/// session of one of these is not briefed again when it holds the same
/// briefing, because a compaction that drops it will be seen and answered.
/// Any other backend is briefed on every new process as before, since that
/// is the only thing that ever gives a compacted agent its briefing back,
/// until it is seen sending ACP's `compaction_update` (see [`signalled`]).
const SIGNALS_COMPACTION: &[&str] = &["claude-acp", "codex-acp"];

/// The backends that sent a `compaction_update` in this process. An agent
/// that sends the protocol's signal once sends it for every compaction,
/// since Hotline asks for it at every `initialize`; one that never has is
/// not trusted to, because a compaction nobody sees loses the briefing for
/// good.
static SIGNALLED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// `backend_id` sent ACP's compaction signal.
pub(super) fn signalled(backend_id: &str) {
    lock(&SIGNALLED).insert(backend_id.to_string());
}

/// Where whether `session_id` on `backend_id` holds its briefing is kept, for
/// a backend whose compaction Hotline sees; `None` for any other.
pub(super) fn record(root: &Path, backend_id: &str, session_id: &str) -> Option<PathBuf> {
    let seen = SIGNALS_COMPACTION.contains(&backend_id) || lock(&SIGNALLED).contains(backend_id);
    seen.then(|| {
        // Provider session ids are the provider's own strings: hashed, so
        // none of them can name a path.
        let name = hex::encode(Sha256::digest(format!("{backend_id}\n{session_id}")));
        paths::acp_briefed_dir(root).join(name)
    })
}

/// The hash a briefing is remembered by.
pub(crate) fn digest(standing: &str) -> String {
    hex::encode(Sha256::digest(standing.as_bytes()))
}

/// Whether the session the record is for was last briefed with `standing`.
pub(super) fn holds(record: Option<&Path>, standing: &str) -> bool {
    record
        .and_then(|path| std::fs::read_to_string(path).ok())
        .is_some_and(|held| held.trim() == digest(standing))
}

/// Writes down that the session was briefed with the standing text hashed
/// to `digest`.
pub(super) fn remember(record: &Path, digest: &str) {
    let written = record
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(record, digest));
    if let Err(error) = written {
        eprintln!(
            "[acp] {} could not be written, so the next start briefs again: {error}",
            record.display()
        );
    }
}

/// Forgets the session's briefing: its agent no longer has it.
pub(super) fn forget(record: &Path) {
    match std::fs::remove_file(record) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => eprintln!("[acp] {} could not be removed: {error}", record.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_backend_whose_compaction_is_seen_keeps_a_record() {
        let root = Path::new("/data");
        assert!(record(root, "claude-acp", "s").is_some());
        assert!(record(root, "codex-acp", "s").is_some());
        assert!(record(root, "cursor", "s").is_none());
        assert_ne!(
            record(root, "claude-acp", "s"),
            record(root, "codex-acp", "s")
        );
        let path = record(root, "claude-acp", "../../etc/passwd").unwrap();
        assert_eq!(path.parent(), Some(paths::acp_briefed_dir(root).as_path()));
    }

    /// A backend not listed keeps a record once it has sent ACP's own
    /// compaction signal in this process.
    #[test]
    fn a_backend_seen_sending_the_protocols_signal_keeps_a_record() {
        let root = Path::new("/data");
        assert!(record(root, "briefing-test-agent", "s").is_none());
        signalled("briefing-test-agent");
        assert!(record(root, "briefing-test-agent", "s").is_some());
    }
}
