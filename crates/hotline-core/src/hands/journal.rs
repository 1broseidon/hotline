//! A link may close after an action took effect but before its reply arrived.
//! Reserve its id durably first. A crash leaves an uncertain result for
//! review. Neither desk repeats the action to find out what happened.
//! No prompt, file contents, arguments, credentials or local paths in
//! `operations`: ids and outcomes alone.
//!
//! `shown` is apart from it on purpose. A person who lets a teammate run
//! commands as this desk's user must be able to read what ran, so for work
//! under that setting alone, once the person allowed it, it keeps what the
//! card showed: the
//! command, cut to [`SHOWN_MAX`] characters, and its directory, or a file
//! action's path, and whether it ran in the teammate's own folder or
//! anywhere on the desk. A command line can hold a secret, so the rows are kept
//! only for the operations Recent activity lists, the file is the owner's
//! alone, nothing here is in a backup or the room log, and no query that
//! answers a peer reads the table.
//!
//! The work setting and its history are written together in desk-work.json.
//!
//! Rows are in the order they were reserved, which is the order their
//! operations started: SQLite's rowid, which each insert takes one past the
//! largest. `at` is when a row last changed, for display, and moves when an
//! operation finishes, so nothing is ordered or paged by it. The rowid only
//! keeps that order while the file is never vacuumed, which renumbers it.

use crate::contract::Reach;
use crate::session::now_ms;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::path::Path;

/// The most characters of a command or path kept for Recent activity.
pub(crate) const SHOWN_MAX: usize = 500;
/// How many incoming operations Recent activity lists on one page, and so
/// how many keep their text.
pub(crate) const RECENT: i64 = 20;
/// The most operations the journal keeps, and for how long.
const KEPT: i64 = 2000;
const KEPT_DAYS: i64 = 90;
pub(crate) const RECORDED: &str = "This operation was already recorded. Look before you repeat it.";

const FAILED: &str = "The desk cannot verify the operation history. No retry was made.";

/// The journal's file in a desk's data folder.
pub(crate) const FILE: &str = "desk-operations.sqlite3";

pub(crate) struct Journal(Connection);

impl Journal {
    pub(crate) fn open(root: &Path) -> Result<Self, String> {
        Self::at(root, FILE)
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
            );
")
            .map_err(|_| FAILED)?;
        // Where it ran, added after the table was first made: a row from
        // before has none, and ran anywhere on the desk.
        let walled: bool = db
            .query_row(
                "SELECT count(*) FROM pragma_table_info('shown') WHERE name='walled'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .map_err(|_| FAILED)?;
        if !walled {
            db.execute_batch("ALTER TABLE shown ADD COLUMN walled INTEGER")
                .map_err(|_| FAILED)?;
        }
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
                 (SELECT rowid FROM operations ORDER BY rowid DESC LIMIT -1 OFFSET ?2)",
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
    pub(crate) fn note(
        &self,
        id: &str,
        text: &str,
        directory: Option<&str>,
        reach: Reach,
    ) -> Result<(), String> {
        self.0
            .execute(
                "INSERT OR IGNORE INTO shown (id,text,directory,walled) VALUES (?1,?2,?3,?4)",
                params![id, cut(text), directory.map(cut), reach == Reach::Workspace],
            )
            .map_err(|_| FAILED)?;
        self.0
            .execute(
                "DELETE FROM shown WHERE id NOT IN
                 (SELECT id FROM operations WHERE incoming=1 ORDER BY rowid DESC LIMIT ?1)",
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

    /// At most `limit` incoming operations, newest first, that started
    /// before the operation `before` when it is given. One no longer kept
    /// has nothing before it: the oldest rows are the ones let go.
    pub(crate) fn page(&self, before: Option<&str>, limit: i64) -> Result<Vec<Recent>, String> {
        let mut q = self.0.prepare("SELECT o.id,grant_id,peer,teammate,action,state,at,s.text,s.directory,s.walled FROM operations o LEFT JOIN shown s ON s.id=o.id WHERE incoming=1 AND (?1 IS NULL OR o.rowid < (SELECT rowid FROM operations WHERE id=?1)) ORDER BY o.rowid DESC LIMIT ?2").map_err(|_| FAILED)?;
        q.query_map(params![before, limit], |r| {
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
                reach: if r.get::<_, Option<bool>>(9)? == Some(true) {
                    Reach::Workspace
                } else {
                    Reach::Machine
                },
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
/// and what ran, while Recent activity still lists it.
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
    /// In the teammate's own folder, or anywhere on the desk: what the
    /// card said. A row whose text is gone says anywhere.
    pub reach: Reach,
}

#[cfg(test)]
impl Journal {
    /// The first page of Recent activity.
    pub(crate) fn recent(&self) -> Result<Vec<Recent>, String> {
        self.page(None, RECENT)
    }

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
    fn a_crash_does_not_make_an_id_reusable() {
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
        assert_eq!(db.state_of("id", true).as_deref(), Some("uncertain"));
        db.finish("id", "done").unwrap();
        assert_eq!(db.recent().unwrap()[0].state, "done");
        assert!(db.reserve(&op).is_err());
    }

    #[test]
    fn what_ran_is_kept_cut_for_the_listed_operations_only_in_a_file_of_the_owners_alone() {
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
            db.note(
                id,
                &"é".repeat(SHOWN_MAX + 9),
                Some("work"),
                Reach::Workspace,
            )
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
        assert_eq!(recent[0].reach, Reach::Workspace);
        // The operation that left the list lost its text; its outcome stays.
        let kept: i64 =
            db.0.query_row("SELECT count(*) FROM shown", [], |r| r.get(0))
                .unwrap();
        assert!(kept <= RECENT);
        assert_eq!(db.state_of("op-00", true).as_deref(), Some("done"));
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

    #[test]
    fn recent_activity_pages_and_retains_text_in_id_order_when_timestamps_tie() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Journal::open(tmp.path()).unwrap();
        let stamp = now_ms();
        for n in 0..45 {
            let id = format!("op-{n:02}");
            db.reserve(&Record {
                id: &id,
                grant: "grant",
                peer: "desk",
                teammate: "person",
                turn: "turn",
                action: "ls",
                incoming: true,
            })
            .unwrap();
            db.0.execute(
                "UPDATE operations SET at=?1 WHERE id=?2",
                params![stamp, id],
            )
            .unwrap();
            db.note(&id, ".", None, Reach::Machine).unwrap();
        }
        // An outgoing operation is never in Recent activity.
        db.reserve(&Record {
            id: "out",
            grant: "desk",
            peer: "desk",
            teammate: "person",
            turn: "turn",
            action: "ls",
            incoming: false,
        })
        .unwrap();
        let mut seen = Vec::new();
        let mut before: Option<String> = None;
        loop {
            let page = db.page(before.as_deref(), RECENT).unwrap();
            assert!(page.len() as i64 <= RECENT);
            let Some(last) = page.last() else { break };
            before = Some(last.id.clone());
            seen.extend(page.into_iter().map(|row| (row.id, row.text.is_some())));
        }
        assert_eq!(seen.len(), 45);
        let mut ids: Vec<&str> = seen.iter().map(|(id, _)| id.as_str()).collect();
        assert!(ids.windows(2).all(|pair| pair[0] > pair[1]));
        ids.dedup();
        assert_eq!(ids.len(), 45, "no row is read twice");
        // Only the newest page keeps what ran.
        assert_eq!(seen.iter().filter(|(_, text)| *text).count() as i64, RECENT);
        assert!(seen[..RECENT as usize].iter().all(|(_, text)| *text));
    }

    /// An operation that finishes after the page it is on was read is on
    /// the next page still: rows are paged by when they started, and their
    /// time moves only for display.
    #[test]
    fn an_operation_finishing_while_its_page_is_unread_is_still_on_it() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Journal::open(tmp.path()).unwrap();
        for n in 0..25 {
            db.reserve(&Record {
                id: &format!("op-{n:02}"),
                grant: "grant",
                peer: "desk",
                teammate: "person",
                turn: "turn",
                action: "shell",
                incoming: true,
            })
            .unwrap();
        }
        let first = db.page(None, RECENT).unwrap();
        assert_eq!(first.len() as i64, RECENT);
        let last = first.last().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        db.finish("op-02", "done").unwrap();
        let next = db.page(Some(&last.id), RECENT).unwrap();
        let ids: Vec<&str> = next.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["op-04", "op-03", "op-02", "op-01", "op-00"]);
        assert_eq!(next[2].state, "done");
        assert!(next[2].at > last.at, "its time is when it finished");
        // An operation no longer kept has no page after it.
        assert!(db.page(Some("gone"), RECENT).unwrap().is_empty());
    }

    #[test]
    fn a_journal_from_before_reach_reads_its_rows_as_anywhere_and_takes_new_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(FILE);
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE operations (
                id TEXT PRIMARY KEY, grant_id TEXT NOT NULL,
                peer TEXT NOT NULL, teammate TEXT NOT NULL, turn_id TEXT NOT NULL,
                action TEXT NOT NULL, state TEXT NOT NULL, at INTEGER NOT NULL, incoming INTEGER NOT NULL
            );
            CREATE TABLE shown (id TEXT PRIMARY KEY, text TEXT NOT NULL, directory TEXT);
            INSERT INTO shown VALUES ('old','ls','~');",
        )
        .unwrap();
        old.execute(
            "INSERT INTO operations VALUES ('old','g','desk','bob','t','shell','done',?1,1)",
            params![now_ms()],
        )
        .unwrap();
        drop(old);
        let db = Journal::open(tmp.path()).unwrap();
        // Opening it twice adds the column once.
        let db2 = Journal::open(tmp.path()).unwrap();
        drop(db2);
        let op = Record {
            id: "new",
            grant: "g",
            peer: "desk",
            teammate: "bob",
            turn: "t",
            action: "ls",
            incoming: true,
        };
        db.reserve(&op).unwrap();
        db.note("new", ".", Some("~/folder"), Reach::Workspace)
            .unwrap();
        let recent = db.recent().unwrap();
        let reach = |id: &str| recent.iter().find(|row| row.id == id).unwrap().reach;
        assert_eq!(reach("old"), Reach::Machine);
        assert_eq!(reach("new"), Reach::Workspace);
    }
}
