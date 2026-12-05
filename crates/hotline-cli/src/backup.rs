//! `hotline backup` and `hotline restore`: the same backup file the app makes
//! in Settings › Backup, for a desk on a server (`docs/backup.md`).
//!
//! A backup of a running desk is made by that desk, over its Door, so it is
//! read as one moment while turns go on. With no desk running, this process
//! takes the room's lock and reads it itself. A restore is never made under
//! a running desk: it takes the room's lock, which a running desk holds, so
//! the person stops the desk first and starts it again after.

use crate::door::{self, Presence};
use crate::room::Room;
use hotline_core::backup;
use hotline_core::contract::{BackupMade, BackupSummary};
use hotline_core::log::Log;
use hotline_core::room_lock::RoomLock;
use serde_json::json;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

/// A large room takes minutes to pack; the Door's usual 30 seconds is for
/// commands that answer at once.
const BACKUP_WAIT: Duration = Duration::from_hours(1);

const NOT_IN_IT: &str = backup::NOT_ENCRYPTED;

fn outcome(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("hotline: {error}");
            ExitCode::from(1)
        }
    }
}

pub fn backup(room: &Room, file: Option<&str>) -> ExitCode {
    outcome(make(room, file))
}

fn make(room: &Room, file: Option<&str>) -> Result<(), String> {
    let chosen = file.map_or_else(|| PathBuf::from(backup::file_name()), PathBuf::from);
    let path = std::path::absolute(&chosen)
        .map_err(|error| format!("{} cannot be used: {error}", chosen.display()))?;
    if path.exists() {
        return Err(format!(
            "{} already exists. Name another file.",
            path.display()
        ));
    }
    let made = if door::presence(&room.root) == Presence::Live {
        let desk = door::running(room)?;
        let answer = door::runtime()?.block_on(door::ask_within(
            &desk,
            "backup.create",
            json!({ "path": path.display().to_string() }),
            BACKUP_WAIT,
        ))?;
        serde_json::from_value::<BackupMade>(answer)
            .map_err(|error| format!("The desk's answer could not be read: {error}"))?
    } else {
        let _held = own_room(room)?;
        backup::create(&Log::open(&room.root), &path)?
    };
    println!(
        "Backed up {} to {} ({}).",
        room.root.display(),
        made.path,
        size(made.size)
    );
    println!("  {}", counts(&made.summary));
    for one in &made.left_out {
        println!("  Left out: {one}");
    }
    println!("  {NOT_IN_IT}");
    Ok(())
}

pub fn restore(room: &Room, file: &str, yes: bool) -> ExitCode {
    outcome(put_back(room, Path::new(file), yes))
}

fn put_back(room: &Room, file: &Path, yes: bool) -> Result<(), String> {
    if door::presence(&room.root) == Presence::Live {
        return Err(format!(
            "Hotline is running on {}. Stop it first (on a server, `sudo systemctl stop hotline`; on a desktop, quit the app), run this again, then start it.",
            room.root.display()
        ));
    }
    let held = own_room(room)?;
    let summary = backup::inspect(&room.root, file)?;
    println!("{}", file.display());
    println!(
        "  Made by Hotline {} on {}, {}.",
        summary.app_version,
        summary.desk_name,
        when(summary.created_at)
    );
    println!("  {}", counts(&summary));
    if !summary.made_here {
        println!("  {}", backup::NOT_MADE_HERE);
    } else if !summary.programs.is_empty() {
        println!(
            "  Its tool sources start these programs: {}",
            summary.programs.join(", ")
        );
    }
    if !summary.lost_here.is_empty() {
        println!(
            "  These are in the desk now and cannot be kept in its backup, so a restore loses them: {}",
            summary.lost_here.join(", ")
        );
    }
    println!();
    println!(
        "Restoring replaces the teammates, conversations, threads, inbox, settings, skills, schedules, tool and inbound sources, and files of the desk at {}.",
        room.root.display()
    );
    println!(
        "Its secrets, sign-ins, paired devices, linked desks and identity stay as they are. A backup of it as it is now is written first, under backups/ in that folder."
    );
    if !yes {
        confirm()?;
    }
    let staged = backup::stage(&Log::open(&room.root), file, Some(&summary.digest))?;
    let Some(done) = backup::apply(&room.root, &held)? else {
        let why = backup::status(&room.root).restore_problem.map_or_else(
            || "The restore was not made.".to_string(),
            |problem| problem.message,
        );
        return Err(why);
    };
    println!(
        "Restored. The desk as it was is saved at {}.",
        staged.safety_backup.display()
    );
    if !done.made_here {
        println!(
            "Its teammates are held: nothing the file brings starts by itself until you run `hotline restore --release` (or Release in Settings › Backup). A message you send one of them runs as usual, and it may wake the others."
        );
        println!("{}", backup::TURN_BACK_ON);
    }
    println!(
        "Provider keys, secrets and sign-ins this desk did not already have are entered again in Settings, and phones pair again only if this is a new desk. Start Hotline to open it."
    );
    Ok(())
}

/// `hotline restore --release`: lets the teammates a restored file brought
/// work. A running desk lets go itself, and runs at once what it held; a
/// stopped one runs it at its next start.
pub fn release(room: &Room) -> ExitCode {
    outcome(let_go(room))
}

fn let_go(room: &Room) -> Result<(), String> {
    let was_held = if door::presence(&room.root) == Presence::Live {
        let desk = door::running(room)?;
        let before = backup::held(&room.root);
        door::runtime()?.block_on(door::ask(&desk, "backup.release", json!({})))?;
        before
    } else {
        let _held = own_room(room)?;
        backup::release(&room.root)?
    };
    if was_held {
        println!("Restored teammates may work: what they bring starts by itself again.");
    } else {
        println!("Nothing was held.");
    }
    Ok(())
}

/// The person types `restore`, or the command was run with `--yes`.
fn confirm() -> Result<(), String> {
    if !io::stdin().is_terminal() {
        return Err("Nothing was changed. To restore without a prompt, add --yes.".into());
    }
    print!("Type restore to go on: ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|error| error.to_string())?;
    if line.trim() == "restore" {
        Ok(())
    } else {
        Err("Nothing was changed.".into())
    }
}

/// The room's lock, for a command that reads or writes the room itself, run
/// as the account that owns it: files this writes belong to whoever runs it,
/// and a desk could not read a room root had written into.
fn own_room(room: &Room) -> Result<RoomLock, String> {
    let root = &room.root;
    let meta = std::fs::metadata(root).map_err(|error| {
        format!(
            "{} cannot be read: {error}. Name the desk's folder with --data.",
            root.display()
        )
    })?;
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions and cannot fail.
        let me = unsafe { libc::geteuid() };
        if meta.uid() != me {
            return Err(format!(
                "{} belongs to another account. Run this as that account, as the desk runs (on a server, `sudo -u hotline hotline …`).",
                root.display()
            ));
        }
    }
    RoomLock::try_take(root)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| {
            format!(
                "Another Hotline desk has {} open. Quit it first.",
                root.display()
            )
        })
}

fn counts(summary: &BackupSummary) -> String {
    [
        (summary.teammates, "teammate"),
        (summary.conversations, "conversation"),
        (summary.threads, "thread"),
        (summary.schedules, "schedule"),
        (summary.skills, "skill"),
        (summary.tool_sources, "tool source"),
        (summary.inbound_sources, "inbound source"),
        (summary.files, "file"),
    ]
    .iter()
    .map(|(count, noun)| format!("{count} {noun}{}", if *count == 1 { "" } else { "s" }))
    .collect::<Vec<_>>()
    .join(" · ")
}

fn size(bytes: i64) -> String {
    let bytes = bytes.max(0) as f64;
    if bytes < 1024.0 * 1024.0 {
        format!("{:.0} KB", (bytes / 1024.0).ceil())
    } else if bytes < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", bytes / 1024.0 / 1024.0)
    } else {
        format!("{:.1} GB", bytes / 1024.0 / 1024.0 / 1024.0)
    }
}

fn when(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map_or_else(
        || "an unknown date".into(),
        |at| {
            at.with_timezone(&chrono::Local)
                .format("%-d %b %Y at %H:%M")
                .to_string()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_as_a_line() {
        let summary = BackupSummary {
            teammates: 1,
            conversations: 2,
            files: 0,
            ..BackupSummary::default()
        };
        assert_eq!(
            counts(&summary),
            "1 teammate · 2 conversations · 0 threads · 0 schedules · 0 skills · 0 tool sources · 0 inbound sources · 0 files"
        );
        assert_eq!(size(2_500_000), "2.4 MB");
        assert_eq!(size(10), "1 KB");
    }
}
