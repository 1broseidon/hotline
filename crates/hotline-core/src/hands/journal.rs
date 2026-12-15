//! A link may close after an action took effect but before its reply arrived.
//! Reserve its id durably first. A crash leaves an uncertain result for
//! review. Neither desk repeats the action to find out what happened.
//! No prompt, file contents, arguments, credentials or local paths in
//! `operations`: a peer's status request is answered from it.
//!
//! `shown` is apart from it on purpose. A person who lets a teammate run
//! commands as this desk's user must be able to read what ran, so for work
//! under that switch alone, once the person allowed it, it keeps what the
//! card showed: the
//! command, cut to [`SHOWN_MAX`] characters, and its directory, or a file
//! action's path. A command line can hold a secret, so the rows are kept
//! only for the operations Recent activity lists, the file is the owner's
//! alone, nothing here is in a backup or the room log, and no query that
//! answers a peer reads the table.

use crate::session::now_ms;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::path::Path;

/// The most characters of a command or path kept for Recent activity.
pub(crate) const SHOWN_MAX: usize = 500;
/// How many incoming operations Recent activity lists, and so how many
/// keep their text.
const RECENT: i64 = 20;

/// The most operations the journal keeps, and for how long.
const KEPT: i64 = 2000;
const KEPT_DAYS: i64 = 90;
pub(crate) const RECORDED: &str =
    "This operation was already recorded. Check its status before continuing.";

const FAILED: &str = "The desk cannot verify the operation history. No retry was made.";

pub(crate) struct Journal(Connection);

impl Journal {
    pub(crate) fn open(root: &Path) -> Result<Self, String> {
        Self::at(root, "desk-operations.sqlite3")
    }

    /// The same record in a file of its own, for calls that are not project
    /// operations (a Space's shared MCP servers), so neither crowds out the
    /// other's recent history.
    pub(crate) fn at(root: &Path, file: &str) -> Result<Self, String> {
        // Resolve the parent first (for example macOS /var -> /private/var),
        // keeping NOFOLLOW on the database itself.
        let path = dunce::canonicalize(root).map_err(|_| FAILED)?.join(file);
        let db = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_NOFOLLOW
                | OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .map_err(|_| FAILED)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(&path, mode).map_err(|_| FAILED)?;
        }
        db.execute_batch("PRAGMA trusted_schema=OFF;
            PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS operations (
                id TEXT PRIMARY KEY, grant_id TEXT NOT NULL,
                peer TEXT NOT NULL, teammate TEXT NOT NULL, turn_id TEXT NOT NULL,
                action TEXT NOT NULL, state TEXT NOT NULL, at INTEGER NOT NULL, incoming INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS recent ON operations(incoming, at DESC);
            CREATE TABLE IF NOT EXISTS shown (
                id TEXT PRIMARY KEY, text TEXT NOT NULL, directory TEXT
            );")
            .map_err(|_| FAILED)?;
        Ok(Self(db))
    }

    /// Whether an operation with this id was ever recorded, on either side.
    pub(crate) fn known(&self, id: &str) -> Result<bool, String> {
        self.0
            .query_row("SELECT 1 FROM operations WHERE id=?1", params![id], |_| {
                Ok(())
            })
            .optional()
            .map(|row| row.is_some())
            .map_err(|_| FAILED.into())
    }

    pub(crate) fn reserve(&self, record: &Record<'_>) -> Result<(), String> {
        // Old history goes as new history comes, with no timer: at most
        // KEPT rows and none older than KEPT_DAYS. An id that old is never
        // sent again, since every id is new to its turn.
        self.0
            .execute(
                "DELETE FROM operations WHERE at < ?1 OR rowid IN
                 (SELECT rowid FROM operations ORDER BY at DESC, rowid DESC LIMIT -1 OFFSET ?2)",
                params![now_ms() - KEPT_DAYS * 86_400_000, KEPT - 1],
            )
            .map_err(|_| FAILED)?;
        let n = self
            .0
            .execute(
                "INSERT OR IGNORE INTO operations VALUES (?1,?2,?3,?4,?5,?6,'uncertain',?7,?8)",
                params![
                    record.id,
                    record.grant,
                    record.peer,
                    record.teammate,
                    record.turn,
                    record.action,
                    now_ms(),
                    record.incoming
                ],
            )
            .map_err(|_| FAILED)?;
        if n != 1 {
            return Err(RECORDED.into());
        }
        Ok(())
    }

    /// Keeps what a reserved operation was, for Recent activity on this
    /// desk, and forgets it for every operation that list no longer shows.
    pub(crate) fn note(&self, id: &str, text: &str, directory: Option<&str>) -> Result<(), String> {
        self.0
            .execute(
                "INSERT OR IGNORE INTO shown VALUES (?1,?2,?3)",
                params![id, cut(text), directory.map(cut)],
            )
            .map_err(|_| FAILED)?;
        self.0
            .execute(
                "DELETE FROM shown WHERE id NOT IN
                 (SELECT id FROM operations WHERE incoming=1 ORDER BY at DESC LIMIT ?1)",
                params![RECENT],
            )
            .map_err(|_| FAILED)?;
        Ok(())
    }

    pub(crate) fn finish(&self, id: &str, state: &str) -> Result<(), String> {
        let n = self
            .0
            .execute(
                "UPDATE operations SET state=?1, at=?2 WHERE id=?3",
                params![state, now_ms(), id],
            )
            .map_err(|_| FAILED)?;
        if n != 1 {
            return Err(FAILED.into());
        }
        Ok(())
    }

    pub(crate) fn status(
        &self,
        id: &str,
        peer: &str,
        teammate: &str,
        grant: &str,
    ) -> Result<Option<String>, String> {
        self.0.query_row("SELECT state FROM operations WHERE id=?1 AND peer=?2 AND teammate=?3 AND grant_id=?4 AND incoming=1",
            params![id,peer,teammate,grant], |r| r.get(0)).optional().map_err(|_| FAILED.into())
    }

    /// A status answer can settle a lost response only for the original
    /// destination and actor. An unsolicited receipt cannot change history.
    pub(crate) fn reconcile(
        &self,
        id: &str,
        peer: &str,
        actor: &str,
        grant: &str,
        state: &str,
    ) -> Result<(), String> {
        let matched = self.0.execute(
            "UPDATE operations SET state=CASE WHEN state='uncertain' AND ?1 != 'running' THEN ?1 ELSE state END
             WHERE id=?2 AND peer=?3 AND teammate=?4 AND grant_id=?5 AND incoming=0",
            params![state,id,peer,actor,grant]
        ).map_err(|_|FAILED)?;
        if matched != 1 {
            return Err(FAILED.into());
        }
        Ok(())
    }

    pub(crate) fn recent(&self) -> Result<Vec<Recent>, String> {
        let mut q=self.0.prepare("SELECT o.id,grant_id,peer,teammate,action,state,at,s.text,s.directory FROM operations o LEFT JOIN shown s ON s.id=o.id WHERE incoming=1 ORDER BY at DESC LIMIT ?1").map_err(|_|FAILED)?;
        q.query_map(params![RECENT], |r| {
            Ok(Recent {
                id: r.get(0)?,
                grant: r.get(1)?,
                peer: r.get(2)?,
                teammate: r.get(3)?,
                action: r.get(4)?,
                state: r.get(5)?,
                at: r.get(6)?,
                text: r.get(7)?,
                directory: r.get(8)?,
            })
        })
        .map_err(|_| FAILED)?
        .collect::<Result<_, _>>()
        .map_err(|_| FAILED.into())
    }
}

/// The first [`SHOWN_MAX`] characters, with an ellipsis where more was cut.
fn cut(text: &str) -> String {
    match text.char_indices().nth(SHOWN_MAX) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// One incoming operation as the journal keeps it: ids and its outcome,
/// and what it was when it was work under the switch.
pub(crate) struct Recent {
    pub id: String,
    pub grant: String,
    pub peer: String,
    pub teammate: String,
    pub action: String,
    pub state: String,
    pub at: i64,
    pub text: Option<String>,
    pub directory: Option<String>,
}

#[cfg(test)]
impl Journal {
    pub(crate) fn state_of(&self, id: &str, incoming: bool) -> Option<String> {
        self.0
            .query_row(
                "SELECT state FROM operations WHERE id=?1 AND incoming=?2",
                params![id, incoming],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    /// Every record's state on one side, oldest first.
    pub(crate) fn states(&self, incoming: bool) -> Vec<String> {
        let mut query = self
            .0
            .prepare("SELECT state FROM operations WHERE incoming=?1 ORDER BY rowid")
            .unwrap();
        query
            .query_map(params![incoming], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}

pub(crate) struct Record<'a> {
    pub id: &'a str,
    pub grant: &'a str,
    pub peer: &'a str,
    pub teammate: &'a str,
    pub turn: &'a str,
    pub action: &'a str,
    pub incoming: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_does_not_make_an_id_reusable_or_disclose_the_status_to_another_peer() {
        let tmp = tempfile::tempdir().unwrap();
        let op = Record {
            id: "id",
            grant: "grant",
            peer: "desk",
            teammate: "person",
            turn: "turn",
            action: "edit",
            incoming: true,
        };
        Journal::open(tmp.path()).unwrap().reserve(&op).unwrap();
        let db = Journal::open(tmp.path()).unwrap();
        assert!(db.reserve(&op).is_err());
        assert_eq!(db.status("id", "other", "person", "grant").unwrap(), None);
        assert_eq!(
            db.status("id", "desk", "person", "grant")
                .unwrap()
                .as_deref(),
            Some("uncertain")
        );
        db.finish("id", "done").unwrap();
        assert_eq!(db.recent().unwrap()[0].state, "done");
        assert!(db.reserve(&op).is_err());
    }

    #[test]
    fn what_ran_is_kept_cut_for_the_listed_operations_only_and_never_answers_a_status() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Journal::open(tmp.path()).unwrap();
        let op = |id: &str| {
            let record = Record {
                id,
                grant: "grant",
                peer: "desk",
                teammate: "person",
                turn: "turn",
                action: "run",
                incoming: true,
            };
            db.reserve(&record).unwrap();
            db.note(id, &"é".repeat(SHOWN_MAX + 9), Some("work"))
                .unwrap();
            db.finish(id, "done").unwrap();
        };
        for n in 0..=RECENT {
            op(&format!("op-{n:02}"));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let recent = db.recent().unwrap();
        assert_eq!(recent.len() as i64, RECENT);
        let text = recent[0].text.as_deref().unwrap();
        assert_eq!(text.chars().count(), SHOWN_MAX + 1);
        assert!(text.ends_with('…'));
        assert_eq!(recent[0].directory.as_deref(), Some("work"));
        // The operation that left the list lost its text; its outcome stays.
        let kept: i64 =
            db.0.query_row("SELECT count(*) FROM shown", [], |r| r.get(0))
                .unwrap();
        assert!(kept <= RECENT);
        assert_eq!(
            db.status("op-00", "desk", "person", "grant")
                .unwrap()
                .as_deref(),
            Some("done")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = tmp.path().join("desk-operations.sqlite3");
            assert_eq!(
                std::fs::metadata(file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
