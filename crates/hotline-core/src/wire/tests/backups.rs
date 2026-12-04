//! A backup names a file on the desk's own disk, so only the desk's own seat
//! makes or reads one: an owner's device, a companion and a linked desk are
//! refused before the handler, and nothing is written for them.

use super::*;
use std::path::Path;

fn backup_commands(path: &str) -> [Command; 3] {
    [
        Command::BackupCreate { path: path.into() },
        Command::BackupInspect { path: path.into() },
        Command::BackupStatus {},
    ]
}

#[test]
fn backups_are_the_desks_own_seat_alone() {
    for command in &backup_commands("/tmp/desk.hotlinebackup") {
        assert!(Seat::Desk.permits(command), "{command:?}");
        assert!(!Seat::Owner.permits(command), "{command:?}");
        assert!(!Seat::Phone.permits(command), "{command:?}");
        assert!(!Seat::Link.permits(command), "{command:?}");
        assert!(Seat::Owner.refusal(command).contains("hotline backup"));
    }
}

#[tokio::test]
async fn backups_through_the_real_handler_answer_the_desk_and_refuse_every_other_seat() {
    use crate::credentials::MemoryStore;
    let root = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let desk = Arc::new(
        crate::desk::Desk::open_with_store(root.path(), Arc::new(MemoryStore::default())).unwrap(),
    );
    let room: Arc<dyn RoomHandle> = desk.clone();
    let path = out.path().join("desk.hotlinebackup");
    let path = path.display().to_string();
    for seat in [Seat::Owner, Seat::Phone, Seat::Link] {
        for (n, cmd) in ["backup.create", "backup.inspect", "backup.status"]
            .iter()
            .enumerate()
        {
            let params = if *cmd == "backup.status" {
                json!({})
            } else {
                json!({ "path": path })
            };
            let answer = remote_control_answer(
                seat,
                &room,
                &desk.log,
                &desk.parts(),
                json!({ "id": n, "cmd": cmd, "params": params }),
            )
            .await;
            assert_eq!(answer["ok"], false, "{seat:?} {cmd}: {answer}");
            assert_eq!(answer["code"], "forbidden", "{seat:?} {cmd}: {answer}");
        }
        assert!(!Path::new(&path).exists(), "{seat:?} wrote a backup");
    }
    let made = remote_control_answer(
        Seat::Desk,
        &room,
        &desk.log,
        &desk.parts(),
        json!({ "id": 1, "cmd": "backup.create", "params": { "path": path } }),
    )
    .await;
    assert_eq!(made["ok"], true, "{made}");
    assert!(Path::new(&path).exists());
    let read = remote_control_answer(
        Seat::Desk,
        &room,
        &desk.log,
        &desk.parts(),
        json!({ "id": 2, "cmd": "backup.inspect", "params": { "path": path } }),
    )
    .await;
    assert_eq!(read["ok"], true, "{read}");
    assert_eq!(
        read["result"]["digest"],
        made["result"]["summary"]["digest"]
    );
    let status = remote_control_answer(
        Seat::Desk,
        &room,
        &desk.log,
        &desk.parts(),
        json!({ "id": 3, "cmd": "backup.status", "params": {} }),
    )
    .await;
    assert_eq!(status["result"]["lastBackup"]["path"], path.as_str());
}
