//! A link may close after an action took effect but before its reply arrived.
//! Reserve its id durably first. A crash leaves an uncertain result for
//! review. Neither desk repeats the action to find out what happened.
//! No prompt, file contents, arguments, credentials or local paths here.

use crate::session::now_ms;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::path::Path;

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
            path,
            OpenFlags::SQLITE_OPEN_NOFOLLOW
                | OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .map_err(|_| FAILED)?;
        db.execute_batch("PRAGMA trusted_schema=OFF;
            PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS operations (
                id TEXT PRIMARY KEY, grant_id TEXT NOT NULL,
                peer TEXT NOT NULL, teammate TEXT NOT NULL, turn_id TEXT NOT NULL,
                action TEXT NOT NULL, state TEXT NOT NULL, at INTEGER NOT NULL, incoming INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS recent ON operations(incoming, at DESC);")
            .map_err(|_| FAILED)?;
        Ok(Self(db))
    }

    pub(crate) fn reserve(&self, record: &Record<'_>) -> Result<(), String> {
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
            return Err(
                "This operation was already recorded. Check its status before continuing.".into(),
            );
        }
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
        let mut q=self.0.prepare("SELECT id,grant_id,peer,teammate,action,state,at FROM operations WHERE incoming=1 ORDER BY at DESC LIMIT 20").map_err(|_|FAILED)?;
        q.query_map([], |r| {
            Ok(Recent {
                id: r.get(0)?,
                grant: r.get(1)?,
                peer: r.get(2)?,
                teammate: r.get(3)?,
                action: r.get(4)?,
                state: r.get(5)?,
                at: r.get(6)?,
            })
        })
        .map_err(|_| FAILED)?
        .collect::<Result<_, _>>()
        .map_err(|_| FAILED.into())
    }
}

/// One incoming operation as the journal keeps it: ids and its outcome.
pub(crate) struct Recent {
    pub id: String,
    pub grant: String,
    pub peer: String,
    pub teammate: String,
    pub action: String,
    pub state: String,
    pub at: i64,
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
}
