//! Real desks and real Ed25519 signatures. The rules themselves are tested
//! where they live, in `hotline_room::members`.
use super::*;
use crate::contract::Space;
use crate::credentials::{MemoryStore, SecretStore};
use crate::desk::Desk;
use crate::remote::ServeOptions;
use crate::wire::Agents;
use std::path::Path;
use std::sync::Arc;

struct TestDesk {
    root: tempfile::TempDir,
    desk: Arc<Desk>,
    store: Arc<MemoryStore>,
    remote: Arc<Remote>,
}
fn open(root: &Path, desk: &Arc<Desk>, store: Arc<dyn SecretStore>, server: bool) -> Arc<Remote> {
    let agents = Agents {
        log: desk.log.clone(),
        room: desk.clone(),
        parts: desk.parts(),
    };
    let served = server.then(|| ServeOptions {
        listen: "127.0.0.1:1".parse().unwrap(),
        public_url: "https://server.example".into(),
        tls_cert: None,
        tls_key: None,
        letsencrypt: None,
        relay: false,
    });
    Remote::open_options(root, Some(agents), store, served, None).unwrap()
}
fn desk_of(server: bool) -> TestDesk {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let desk = Arc::new(Desk::open_with_store(root.path(), store.clone()).unwrap());
    let remote = open(root.path(), &desk, store.clone(), server);
    TestDesk {
        root,
        desk,
        store,
        remote,
    }
}
impl TestDesk {
    fn key(&self) -> String {
        self.remote.member_key().unwrap()
    }
    fn records(&self) -> Vec<SpaceMemberRecord> {
        self.remote.members_answer().unwrap().records
    }
    /// Pairs `joiner` into this desk's Space as the pairing package will:
    /// the joiner's proof inside the channel, the admission, the hand-over.
    fn pair(&self, space: &Space, joiner: &TestDesk) -> Result<Change, String> {
        crate::spaces::join(&joiner.desk.log, space)?;
        let subject = joiner.remote.member_subject()?;
        let proof = joiner.remote.join_proof(&space.id, &self.key())?;
        assert!(verify_join_proof(
            &proof,
            &space.id,
            &subject.key,
            &self.key()
        ));
        assert_eq!(Some(&proof.sign_key), subject.sign_key.as_ref());
        self.remote.admit_member(subject)?;
        let root = self.remote.list()?.root().to_string();
        joiner.remote.join_members(&root, self.records())
    }
}
fn founded() -> (TestDesk, Space) {
    let studio = desk_of(false);
    let space = crate::spaces::ensure(&studio.desk.log).unwrap();
    studio.remote.found_members().unwrap();
    (studio, space)
}
fn phone(name: &str) -> SpaceMemberSubject {
    SpaceMemberSubject {
        id: name.into(),
        key: URL_SAFE_NO_PAD.encode([7u8; 32]),
        sign_key: None,
        name: Some(name.into()),
        reach: None,
        kind: Some(SpaceMemberKind::Phone),
    }
}
fn desk_rows(answer: &SpaceMembersAnswer) -> Vec<(bool, SpaceDeskState)> {
    let mut rows: Vec<_> = answer
        .members
        .desks
        .iter()
        .map(|desk| (desk.is_self, desk.state))
        .collect();
    rows.sort_by_key(|(is_self, _)| !is_self);
    rows
}

#[tokio::test]
async fn the_signing_key_is_made_once_kept_with_the_noise_identity_and_never_replaced() {
    let studio = desk_of(false);
    let path = studio.root.path().join("remote-sign-identity.json");
    assert!(!path.exists());
    let subject = studio.remote.member_subject().unwrap();
    assert_eq!(subject.kind, Some(SpaceMemberKind::Desktop));
    assert_eq!(studio.remote.member_subject().unwrap(), subject);
    assert!(path.exists());
    assert!(
        studio
            .root
            .path()
            .join("remote-noise-identity.json")
            .exists()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |name: &str| {
            std::fs::metadata(studio.root.path().join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(
            mode("remote-sign-identity.json"),
            mode("remote-noise-identity.json")
        );
    }
    let after_restart = open(
        studio.root.path(),
        &studio.desk,
        studio.store.clone(),
        false,
    );
    let again = after_restart.member_subject().unwrap();
    assert_eq!((again.key, again.sign_key), (subject.key, subject.sign_key));

    // Before a Space's root is pinned a lost key is made again; after, the
    // Space knows this desk by the old one, and a new one is refused.
    crate::spaces::ensure(&studio.desk.log).unwrap();
    studio.remote.found_members().unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(studio.remote.member_subject().is_err());
    assert!(studio.remote.set_space_comms(false).is_err());
    assert!(!path.exists());
}

#[tokio::test]
async fn a_founded_space_lists_its_desks_devices_and_history_and_a_paired_desk_reads_the_same_list()
{
    let (studio, space) = founded();
    // Founding again changes nothing.
    let root = studio.remote.list().unwrap().root().to_string();
    assert_eq!(studio.remote.found_members().unwrap().root(), root);
    let alone = studio.remote.members_answer().unwrap();
    assert_eq!(alone.members.space, space);
    assert_eq!(desk_rows(&alone), [(true, SpaceDeskState::InSpace)]);
    assert!(alone.members.comms && alone.members.devices.is_empty());
    assert_eq!(alone.records.len(), 1);

    let mini = desk_of(false);
    assert!(mini.remote.members_answer().is_none());
    assert!(mini.remote.member(&studio.key()).is_none());
    let change = studio.pair(&space, &mini).unwrap();
    assert_eq!(change.desks.len(), 2);
    assert_eq!(
        mini.remote.member(&studio.key()).unwrap().kind,
        SpaceMemberKind::Desktop
    );
    assert_eq!(
        studio.remote.member(&mini.key()).unwrap().kind,
        SpaceMemberKind::Desktop
    );
    assert_eq!(mini.remote.members_digest(), studio.remote.members_digest());

    // Either desktop admits for the Space; the other learns it by a merge.
    let (record, change) = mini.remote.admit_member(phone("phone")).unwrap();
    assert_eq!(change.devices.len(), 1);
    assert_ne!(mini.remote.members_digest(), studio.remote.members_digest());
    studio.remote.set_space_comms(false).unwrap();
    let change = studio.remote.merge_members(mini.records()).unwrap();
    assert_eq!(
        (change.devices.len(), change.dropped, change.stored),
        (1, 0, true)
    );
    let change = mini.remote.merge_members(studio.records()).unwrap();
    assert!(change.settings && change.devices.is_empty());
    assert_eq!(mini.remote.members_digest(), studio.remote.members_digest());
    assert_eq!(
        studio.remote.member(&record.subject.key).unwrap().kind,
        SpaceMemberKind::Phone
    );

    let offline = |member: &Member| {
        assert_eq!(member.subject.key, mini.key());
        SpaceDeskState::Offline
    };
    let answer = studio.remote.members_answer_with(&offline).unwrap();
    assert_eq!(
        desk_rows(&answer),
        [
            (true, SpaceDeskState::InSpace),
            (false, SpaceDeskState::Offline)
        ]
    );
    assert_eq!(answer.members.devices[0].name, "phone");
    assert!(!answer.members.comms);
    assert_eq!(answer.members.log.len(), 4);
    assert_eq!(answer.records.len(), 4);
    assert_eq!(answer.members.log[0].record_type, SpaceMemberType::Setting);
    // What a phone is sent reads back as the records that were signed.
    let wire = serde_json::to_string(&answer).unwrap();
    assert!(!wire.contains("null"));
    let read: SpaceMembersAnswer = serde_json::from_str(&wire).unwrap();
    assert_eq!(read.records, answer.records);
    assert_eq!(
        studio.remote.merge_members(read.records).unwrap(),
        Change::default()
    );
}

#[tokio::test]
async fn a_record_whose_signature_does_not_verify_is_dropped() {
    let (studio, space) = founded();
    let mini = desk_of(false);
    studio.pair(&space, &mini).unwrap();
    let (record, _) = mini.remote.admit_member(phone("phone")).unwrap();
    let mut renamed = record.clone();
    renamed.subject.name = Some("another phone".into());
    let mut resigned = record.clone();
    resigned.sig = URL_SAFE_NO_PAD.encode([1u8; 64]);
    // Signed by a key that is not in the list, under mini's name.
    let stranger = desk_of(false);
    let mut forged = record.clone();
    forged.subject.key = URL_SAFE_NO_PAD.encode([9u8; 32]);
    let forged = stranger.remote.signed(forged).unwrap();

    let change = studio
        .remote
        .merge_members(vec![renamed, resigned, forged])
        .unwrap();
    assert_eq!((change.dropped, change.stored), (3, false));
    assert!(studio.remote.member(&record.subject.key).is_none());
    assert_eq!(
        studio
            .remote
            .merge_members(vec![record])
            .unwrap()
            .devices
            .len(),
        1
    );

    assert!(!verify("not a key", b"message", "not a signature"));
}

#[tokio::test]
async fn a_join_proof_holds_for_one_space_and_one_pair_of_keys() {
    let studio = desk_of(false);
    let mini = desk_of(false);
    let space = "8f6f1f0e-5a0b-4c58-9b0e-2f3f1b1c7a11";
    let proof = mini.remote.join_proof(space, &studio.key()).unwrap();
    assert!(verify_join_proof(&proof, space, &mini.key(), &studio.key()));
    assert!(!verify_join_proof(
        &proof,
        space,
        &studio.key(),
        &mini.key()
    ));
    assert!(!verify_join_proof(
        &proof,
        "another space",
        &mini.key(),
        &studio.key()
    ));
    let other = studio.remote.join_proof(space, &studio.key()).unwrap();
    let borrowed = JoinProof {
        sign_key: other.sign_key,
        sig: proof.sig,
    };
    assert!(!verify_join_proof(
        &borrowed,
        space,
        &mini.key(),
        &studio.key()
    ));
}

#[tokio::test]
async fn a_server_is_admitted_as_a_server_founds_nothing_and_signs_only_its_own_leaving() {
    let server = desk_of(true);
    let space = crate::spaces::ensure(&server.desk.log).unwrap();
    assert!(server.remote.found_members().is_err());
    assert!(server.remote.members_answer().is_none());
    crate::spaces::leave(&server.desk.log, &space.id).unwrap();

    let (studio, space) = founded();
    studio.pair(&space, &server).unwrap();
    assert_eq!(
        studio.remote.member(&server.key()).unwrap().kind,
        SpaceMemberKind::Server
    );
    assert_eq!(
        server.remote.member(&studio.key()).unwrap().kind,
        SpaceMemberKind::Desktop
    );
    // Its own list refuses what it signs about anyone else, and so does
    // every other desk's.
    assert!(server.remote.admit_member(phone("phone")).is_err());
    assert!(server.remote.remove_member(&studio.key(), true).is_err());
    assert!(server.remote.set_space_comms(false).is_err());
    let admission = server
        .remote
        .sign_member(SpaceMemberType::Device, phone("phone"), Map::new())
        .unwrap();
    let change = studio.remote.merge_members(vec![admission]).unwrap();
    assert_eq!((change.dropped, change.stored), (1, false));

    let (leaving, change) = server.remote.remove_member(&server.key(), false).unwrap();
    assert!(change.removed_self);
    assert!(server.remote.member(&studio.key()).is_none());
    assert!(server.remote.members_answer().is_none());
    let change = studio.remote.merge_members(vec![leaving]).unwrap();
    assert_eq!(change.removed, [server.key()]);
    assert!(!change.removed_self);
}

#[tokio::test]
async fn removing_a_compromised_desk_takes_out_what_it_admitted_and_only_a_new_pairing_returns_it()
{
    let (studio, space) = founded();
    let mini = desk_of(false);
    studio.pair(&space, &mini).unwrap();
    let (phone_in, _) = mini.remote.admit_member(phone("phone")).unwrap();
    studio.remote.merge_members(mini.records()).unwrap();

    let kept = studio.remote.removal_falls_out(&mini.key(), false).unwrap();
    assert_eq!(kept, Vec::new());
    let falls = studio.remote.removal_falls_out(&mini.key(), true).unwrap();
    assert_eq!(falls.len(), 1);
    assert_eq!(falls[0].subject.key, phone_in.subject.key);
    let old_list = mini.records();
    let (removal, change) = studio.remote.remove_member(&mini.key(), true).unwrap();
    assert_eq!(change.removed.len(), 2);
    assert_eq!(removal.ext["keeps"], json!([]));
    assert!(studio.remote.member(&mini.key()).is_none());
    // Its old list, and its old admission replayed, bring nothing back.
    let change = studio.remote.merge_members(old_list).unwrap();
    assert_eq!(change, Change::default());
    // Mini hears of it and is out on the spot; sync cannot put it back.
    let change = mini.remote.merge_members(studio.records()).unwrap();
    assert!(change.removed_self);
    assert!(mini.remote.member(&studio.key()).is_none());
    assert!(mini.remote.merge_members(studio.records()).is_err());

    // A new pairing names the removal, and the phone is the person's to add again.
    let change = studio.pair(&space, &mini).unwrap();
    assert_eq!(change.desks.len(), 1);
    let readmission = studio.remote.member(&mini.key()).unwrap().admission;
    let record = studio
        .records()
        .into_iter()
        .find(|record| list::record_id(record).as_deref() == Some(&readmission))
        .unwrap();
    assert_eq!(
        record.ext["after"],
        json!([list::record_id(&removal).unwrap()])
    );
    assert!(studio.remote.member(&phone_in.subject.key).is_none());
    assert!(mini.remote.member(&studio.key()).is_some());
}

#[tokio::test]
async fn a_desk_admitted_by_a_record_it_took_no_part_in_is_in_no_space() {
    let (studio, space) = founded();
    let mini = desk_of(false);
    // Studio signs an admission of mini without mini's pairing, and mini is
    // handed the list by a desk it happens to be linked into the Space with.
    crate::spaces::join(&mini.desk.log, &space).unwrap();
    studio
        .remote
        .admit_member(mini.remote.member_subject().unwrap())
        .unwrap();
    assert!(mini.remote.merge_members(studio.records()).is_err());
    assert!(mini.remote.member(&studio.key()).is_none());
    assert!(mini.remote.members_answer().is_none());
    assert!(
        mini.remote
            .sign_member(SpaceMemberType::Device, phone("phone"), Map::new())
            .is_err()
    );
}

#[tokio::test]
async fn snapshot_v2_compiles_v1_enforces_authority_epoch_conflicts_and_relay_past_cap() {
    use list::{SnapshotError, SnapshotOutcome};
    let (studio, space) = founded();
    let mini = desk_of(false);
    let server = desk_of(true);
    let outsider = desk_of(false);
    studio.pair(&space, &mini).unwrap();
    studio.pair(&space, &server).unwrap();
    studio.remote.admit_member(phone("phone-1")).unwrap();
    studio.remote.set_space_comms(false).unwrap();
    // Drop snapshot if any so we test fresh compilation from v1 records -> epoch 1.
    let snap_id = format!("{}:{}", list::SNAPSHOT_KIND, space.id);
    studio
        .desk
        .log
        .append(
            &crate::log::StreamId::Room,
            &json!({"id": snap_id, "kind": list::SNAPSHOT_KIND, "deleted": true, "ts": 0}),
        )
        .unwrap();
    let compiled = studio.remote.ensure_snapshot().unwrap().unwrap();
    assert_eq!(compiled.v, 2);
    assert_eq!(compiled.epoch, 1);
    assert_eq!(compiled.space, space.id);
    assert!(!compiled.comms);
    assert_eq!(compiled.members.len(), 4); // studio, mini, server, phone-1
    // Served answer carries snapshot alongside v1 records compatibility projection.
    let answer = studio.remote.members_answer().unwrap();
    assert_eq!(answer.snapshot.as_ref(), Some(&compiled));
    assert_ne!(answer.records, []);

    // Mini (active desktop) advances to epoch 2, then stale epoch 1 is rejected.
    mini.remote.merge_members(studio.records()).unwrap();
    mini.remote.accept_snapshot(&compiled).unwrap();
    let mut e2 = compiled.clone();
    e2.epoch = 2;
    e2.comms = true;
    e2.comms_seq += 1;
    e2.signer = mini.remote.status_desktop_id();
    let e2 = mini.remote.sign_snapshot(e2).unwrap();
    assert_eq!(
        studio.remote.accept_snapshot(&e2).unwrap(),
        SnapshotOutcome::Updated
    );
    assert_eq!(
        studio.remote.accept_snapshot(&compiled).unwrap_err(),
        SnapshotError::Stale
    );
    // Identical same-epoch snapshot is idempotent.
    assert_eq!(
        studio.remote.accept_snapshot(&e2).unwrap(),
        SnapshotOutcome::Unchanged
    );

    // Conflicting same-epoch snapshot (different canonical id) fails closed!
    let mut e2_conflict = compiled;
    e2_conflict.epoch = 2;
    e2_conflict.comms = false;
    e2_conflict.signer = studio.remote.status_desktop_id();
    e2_conflict.members.retain(|m| m.key != server.key()); // removes server in conflict
    let e2_conflict = studio.remote.sign_snapshot(e2_conflict).unwrap();
    assert_eq!(
        studio.remote.accept_snapshot(&e2_conflict).unwrap_err(),
        SnapshotError::Conflict
    );
    // Current epoch 2 snapshot remained untouched.
    assert_eq!(studio.remote.current_snapshot().unwrap(), e2);

    // Server cannot sign snapshot changes (only v1 self-leave is allowed).
    let mut by_server = e2;
    by_server.epoch = 3;
    by_server.signer = server.remote.status_desktop_id();
    let by_server = server.remote.sign_snapshot(by_server).unwrap();
    assert_eq!(
        studio.remote.accept_snapshot(&by_server).unwrap_err(),
        SnapshotError::Unauthorized
    );

    // Server emits v1 self-leave record, which desktop compiles into epoch 3.
    let self_leave = server
        .remote
        .sign_member(
            SpaceMemberType::Remove,
            SpaceMemberSubject {
                id: server.remote.status_desktop_id(),
                key: server.key(),
                sign_key: None,
                name: None,
                reach: None,
                kind: None,
            },
            {
                let mut ext = Map::new();
                ext.insert("keeps".into(), json!([]));
                ext
            },
        )
        .unwrap();
    studio.remote.merge_members(vec![self_leave]).unwrap();
    let after_leave = studio.remote.current_snapshot().unwrap();
    assert_eq!(after_leave.epoch, 3);
    assert!(after_leave.members.iter().all(|m| m.key != server.key()));

    // Removed server key and non-member outsider key cannot sign epoch 4.
    let mut by_removed = after_leave.clone();
    by_removed.epoch = 4;
    by_removed.signer = server.remote.status_desktop_id();
    let by_removed = server.remote.sign_snapshot(by_removed).unwrap();
    assert_eq!(
        studio.remote.accept_snapshot(&by_removed).unwrap_err(),
        SnapshotError::Unauthorized
    );
    let mut by_outsider = after_leave.clone();
    by_outsider.epoch = 4;
    by_outsider.signer = outsider.remote.status_desktop_id();
    let by_outsider = outsider.remote.sign_snapshot(by_outsider).unwrap();
    assert_eq!(
        studio.remote.accept_snapshot(&by_outsider).unwrap_err(),
        SnapshotError::Unauthorized
    );

    // Relay edits succeed on the snapshot even after v1 `RECORDS_MAX` is reached.
    // Fill v1 room log with valid comms records up to RECORDS_MAX without O(N^2) list reloads.
    let mut count = studio.records().len();
    let root = studio.remote.list().unwrap().root().to_string();
    let me = studio.remote.member_subject().unwrap();
    let signer = studio
        .remote
        .list()
        .unwrap()
        .signs_as(&me.key, me.sign_key.as_deref().unwrap_or_default())
        .unwrap();
    let mut events = Vec::with_capacity(list::RECORDS_MAX);
    while count < list::RECORDS_MAX {
        let mut ext = Map::new();
        ext.insert("on".into(), json!(count.is_multiple_of(2)));
        ext.insert("root".into(), root.clone().into());
        ext.insert("signerAdmission".into(), signer.admission.clone().into());
        let rec = studio
            .remote
            .signed(SpaceMemberRecord {
                v: 1,
                space: space.id.clone(),
                record_type: SpaceMemberType::Setting,
                subject: SpaceMemberSubject {
                    id: list::COMMS.into(),
                    key: String::new(),
                    sign_key: None,
                    name: None,
                    reach: None,
                    kind: None,
                },
                signer: signer.subject.id.clone(),
                seq: (count + 1) as u64,
                ts: now(),
                ext,
                sig: String::new(),
            })
            .unwrap();
        let id = list::record_id(&rec).unwrap();
        events.push(
            json!({"id": format!("{}:{}", list::KIND, id), "kind": list::KIND, "record": rec, "ts": 0}),
        );
        count += 1;
    }
    for event in &events {
        studio
            .desk
            .log
            .append(&crate::log::StreamId::Room, event)
            .unwrap();
    }
    let prev_rev = studio.remote.relay_choice().revision;
    studio
        .remote
        .choose_relay(prev_rev.as_deref(), None)
        .unwrap();
    let after_relay = studio.remote.current_snapshot().unwrap();
    assert!(after_relay.epoch > after_leave.epoch);
    assert!(after_relay.relay.is_none());
    // Comms toggle also succeeds past RECORDS_MAX.
    studio.remote.set_space_comms(false).unwrap();
    assert!(!studio.remote.current_snapshot().unwrap().comms);
}

#[tokio::test]
async fn initial_snapshot_requires_v1_desktop_authority_and_allows_late_joiner_epoch() {
    use list::{SnapshotError, SnapshotOutcome};
    let (studio, space) = founded();
    let mini = desk_of(false);
    let server = desk_of(true);
    studio.pair(&space, &mini).unwrap();
    studio.pair(&space, &server).unwrap();
    let snap_id = format!("{}:{}", list::SNAPSHOT_KIND, space.id);
    // Drop snapshots on studio so current is None, testing uninitialized acceptance.
    studio
        .desk
        .log
        .append(
            &crate::log::StreamId::Room,
            &json!({"id": snap_id, "kind": list::SNAPSHOT_KIND, "deleted": true, "ts": 0}),
        )
        .unwrap();
    assert!(studio.remote.current_snapshot().is_none());

    // Build a forged initial snapshot claiming server is a desktop.
    let members = studio.remote.list().unwrap();
    let mut forged = list::compile_snapshot(
        &space.id,
        &members,
        None,
        members
            .desks
            .iter()
            .find(|d| d.subject.key == studio.key())
            .unwrap(),
    );
    for m in &mut forged.members {
        if m.key == server.key() {
            m.kind = SpaceMemberKind::Desktop;
        }
    }
    forged.signer = server.remote.status_desktop_id();
    let forged = server.remote.sign_snapshot(forged).unwrap();
    assert_eq!(
        studio.remote.accept_snapshot(&forged).unwrap_err(),
        SnapshotError::Unauthorized
    );

    // Late-joining desktop with v1 records but no snapshot accepts epoch 5 signed by studio.
    mini.remote.merge_members(studio.records()).unwrap();
    mini.desk
        .log
        .append(
            &crate::log::StreamId::Room,
            &json!({"id": snap_id, "kind": list::SNAPSHOT_KIND, "deleted": true, "ts": 0}),
        )
        .unwrap();
    let mut e5 = list::compile_snapshot(
        &space.id,
        &members,
        None,
        members
            .desks
            .iter()
            .find(|d| d.subject.key == studio.key())
            .unwrap(),
    );
    e5.epoch = 5;
    let e5 = studio.remote.sign_snapshot(e5).unwrap();
    assert_eq!(
        mini.remote.accept_snapshot(&e5).unwrap(),
        SnapshotOutcome::Updated
    );
    assert_eq!(mini.remote.current_snapshot().unwrap().epoch, 5);
}

fn fill_v1_to_cap(studio: &TestDesk, space_id: &str) {
    let mut count = studio.records().len();
    let root = studio.remote.list().unwrap().root().to_string();
    let me = studio.remote.member_subject().unwrap();
    let signer = studio
        .remote
        .list()
        .unwrap()
        .signs_as(&me.key, me.sign_key.as_deref().unwrap_or_default())
        .unwrap();
    while count < list::RECORDS_MAX {
        let mut ext = Map::new();
        ext.insert("on".into(), json!(count.is_multiple_of(2)));
        ext.insert("root".into(), root.clone().into());
        ext.insert("signerAdmission".into(), signer.admission.clone().into());
        let rec = studio
            .remote
            .signed(SpaceMemberRecord {
                v: 1,
                space: space_id.to_string(),
                record_type: SpaceMemberType::Setting,
                subject: SpaceMemberSubject {
                    id: list::COMMS.into(),
                    key: String::new(),
                    sign_key: None,
                    name: None,
                    reach: None,
                    kind: None,
                },
                signer: signer.subject.id.clone(),
                seq: (count + 1) as u64,
                ts: now(),
                ext,
                sig: String::new(),
            })
            .unwrap();
        let id = list::record_id(&rec).unwrap();
        studio
            .desk
            .log
            .append(
                &crate::log::StreamId::Room,
                &json!({"id": format!("{}:{}", list::KIND, id), "kind": list::KIND, "record": rec, "ts": 0}),
            )
            .unwrap();
        count += 1;
    }
}

#[tokio::test]
async fn concurrent_epoch_one_conflict_reconciles_fail_closed_at_epoch_two() {
    let (studio, space) = founded();
    let mini = desk_of(false);
    studio.pair(&space, &mini).unwrap();
    mini.remote.merge_members(studio.records()).unwrap();

    // Ensure both desktops independently compile conflicting epoch 1 snapshots
    // (one with comms: false, one with comms: true).
    let snap_id = format!("{}:{}", list::SNAPSHOT_KIND, space.id);
    for desk in [&studio, &mini] {
        desk.desk
            .log
            .append(
                &crate::log::StreamId::Room,
                &json!({"id": snap_id, "kind": list::SNAPSHOT_KIND, "deleted": true, "ts": 0}),
            )
            .unwrap();
    }
    let mut studio_e1 = studio.remote.ensure_snapshot().unwrap().unwrap();
    studio_e1.comms = false;
    let studio_e1 = studio.remote.sign_snapshot(studio_e1).unwrap();
    studio
        .desk
        .log
        .append(
            &crate::log::StreamId::Room,
            &json!({"id": snap_id, "kind": list::SNAPSHOT_KIND, "snapshot": studio_e1, "ts": 1}),
        )
        .unwrap();

    let mut mini_e1 = mini.remote.ensure_snapshot().unwrap().unwrap();
    mini_e1.comms = true;
    let mini_e1 = mini.remote.sign_snapshot(mini_e1).unwrap();
    mini.desk
        .log
        .append(
            &crate::log::StreamId::Room,
            &json!({"id": snap_id, "kind": list::SNAPSHOT_KIND, "snapshot": mini_e1, "ts": 1}),
        )
        .unwrap();

    // Strict `verify_snapshot` / `accept_snapshot` still rejects conflicts.
    assert_eq!(
        studio.remote.accept_snapshot(&mini_e1).unwrap_err(),
        list::SnapshotError::Conflict
    );

    // Deterministic reconciler elects min(studio.id, mini.id). When the leader
    // is offline, the follower reconciles immediately fail-closed (`comms: false`)
    // instead of stalling behind a partitioned leader.
    let (leader, follower, leader_cand, follower_cand) =
        if studio.remote.status_desktop_id() < mini.remote.status_desktop_id() {
            (&studio, &mini, &mini_e1, &studio_e1)
        } else {
            (&mini, &studio, &studio_e1, &mini_e1)
        };
    assert!(leader.remote.accept_peer_snapshot(leader_cand).unwrap());
    let reconciled = leader.remote.current_snapshot().unwrap();
    assert_eq!(reconciled.epoch, 2);
    assert!(!reconciled.comms);
    assert_eq!(reconciled.comms_seq, studio_e1.comms_seq + 1);

    assert!(follower.remote.accept_peer_snapshot(&reconciled).unwrap());
    assert_eq!(follower.remote.current_snapshot().unwrap(), reconciled);

    // Offline follower facing an authentic conflict also reconciles fail-closed
    // without waiting for an unreachable leader.
    follower
        .desk
        .log
        .append(
            &crate::log::StreamId::Room,
            &json!({"id": snap_id, "kind": list::SNAPSHOT_KIND, "snapshot": leader_cand, "ts": 2}),
        )
        .unwrap();
    assert!(!follower.remote.accept_peer_snapshot(leader_cand).unwrap());
    assert!(follower.remote.accept_peer_snapshot(follower_cand).unwrap());
    let offline_reconciled = follower.remote.current_snapshot().unwrap();
    assert_eq!(offline_reconciled.epoch, 2);
    assert!(!offline_reconciled.comms);
}

#[tokio::test]
async fn relay_seq_advances_monotonically_across_select_clear_unrelated_and_reselect_past_cap() {
    let (studio, space) = founded();
    let relay = desk_of(true);
    studio.pair(&space, &relay).unwrap();
    studio.remote.ensure_snapshot().unwrap();
    fill_v1_to_cap(&studio, &space.id);
    relay.remote.merge_members(studio.records()).unwrap();

    let members = studio.remote.list().unwrap();
    let studio_admission = members.trusts(&studio.key()).unwrap().admission.clone();
    let relay_admission = members.trusts(&relay.key()).unwrap().admission.clone();
    let v1_seq = members.next_seq(list::RELAY).unwrap().saturating_sub(1);
    let rev0 = studio.remote.relay_choice().revision;
    let sign_offer = |seq: u64, previous: Option<String>| {
        let mut offer = crate::contract::SpaceRelayOffer {
            space: space.id.clone(),
            root: members.root().to_string(),
            seq,
            previous,
            owner: studio_admission.clone(),
            desk_id: relay.remote.status_desktop_id(),
            key: relay.key(),
            admission: relay_admission.clone(),
            base: "https://relay.example.com".into(),
            sig: String::new(),
        };
        let mut bytes = b"hotline-space-relay-offer-v1\0".to_vec();
        bytes.extend(serde_json::to_vec(&offer).unwrap());
        offer.sig = URL_SAFE_NO_PAD.encode(relay.remote.signing_key().unwrap().sign(&bytes));
        offer
    };

    let offer1 = sign_offer(v1_seq + 1, rev0.clone());
    studio
        .remote
        .choose_relay(rev0.as_deref(), Some(&offer1))
        .unwrap();
    let s1 = studio.remote.current_snapshot().unwrap();
    assert_eq!(s1.relay_seq, v1_seq + 1);
    let rev1 = studio.remote.relay_choice().revision;
    assert_ne!(rev1, rev0);

    // Clear relay -> seq S+1, disabled revision changes.
    studio.remote.choose_relay(rev1.as_deref(), None).unwrap();
    let s2 = studio.remote.current_snapshot().unwrap();
    assert_eq!(s2.relay, None);
    assert_eq!(s2.relay_seq, v1_seq + 2);
    let rev2 = studio.remote.relay_choice().revision;
    assert_ne!(rev2, rev1);
    assert!(rev2.is_some());

    // Unrelated comms update -> relay_seq stays S+1 and revision stays stable.
    studio.remote.set_space_comms(false).unwrap();
    let s3 = studio.remote.current_snapshot().unwrap();
    assert_eq!(s3.relay_seq, v1_seq + 2);
    assert_eq!(studio.remote.relay_choice().revision, rev2);

    // Re-select relay -> seq S+2.
    let offer2 = sign_offer(v1_seq + 3, rev2.clone());
    studio
        .remote
        .choose_relay(rev2.as_deref(), Some(&offer2))
        .unwrap();
    let s4 = studio.remote.current_snapshot().unwrap();
    assert_eq!(s4.relay_seq, v1_seq + 3);
    assert_eq!(s4.relay, Some(offer2));
}

#[tokio::test]
async fn migrate_legacy_comms_propagates_failure() {
    let (studio, space) = founded();
    let peer = desk_of(true);
    studio.pair(&space, &peer).unwrap();
    // Create a confirmed Space link previously marked `paused: true`, and no snapshot.
    studio
        .desk
        .log
        .append(
            &crate::log::StreamId::Room,
            &json!({
                "kind": "desk_link",
                "id": format!("desk_link:{}", peer.remote.status_desktop_id()),
                "deskId": peer.remote.status_desktop_id(),
                "name": "Peer",
                "dials": true,
                "key": peer.key(),
                "paused": true,
                "space": {"bound": {"id": space.id, "key": peer.key()}},
                "ts": 1,
            }),
        )
        .unwrap();
    let snap_id = format!("{}:{}", list::SNAPSHOT_KIND, space.id);
    studio
        .desk
        .log
        .append(
            &crate::log::StreamId::Room,
            &json!({"id": snap_id, "kind": list::SNAPSHOT_KIND, "deleted": true, "ts": 2}),
        )
        .unwrap();
    // Corrupt the signing identity so `set_space_comms(false)` fails and must propagate.
    studio.remote.sign_identity.write(b"not-json").unwrap();
    let err = studio.remote.migrate_legacy_comms();
    assert!(err.is_err(), "expected migrate_legacy_comms to return Err");
}

#[tokio::test]
async fn divergent_epoch_relay_seq_fork_converges_both_orders_with_comms_off_and_restart() {
    for order_a_to_b_first in [true, false] {
        let (a, space) = founded();
        let b = desk_of(false);
        let c = desk_of(true);
        a.pair(&space, &b).unwrap();
        a.pair(&space, &c).unwrap();
        b.remote.merge_members(a.records()).unwrap();
        c.remote.merge_members(a.records()).unwrap();

        let base_snap = a.remote.ensure_snapshot().unwrap().unwrap();
        assert!(b.remote.accept_peer_snapshot(&base_snap).unwrap());
        assert!(c.remote.accept_peer_snapshot(&base_snap).unwrap());
        fill_v1_to_cap(&a, &space.id);
        fill_v1_to_cap(&b, &space.id);
        let base_e = base_snap.epoch;
        let base_s = base_snap.relay_seq;
        let base_c = base_snap.comms_seq;
        assert!(base_snap.comms);

        // Partition A from B & C:
        // A toggles comms Off -> On -> Off => (E+3, S, Off).
        a.remote.set_space_comms(false).unwrap();
        a.remote.set_space_comms(true).unwrap();
        a.remote.set_space_comms(false).unwrap();
        let snap_a = a.remote.current_snapshot().unwrap();
        assert_eq!(snap_a.epoch, base_e + 3);
        assert_eq!(snap_a.relay_seq, base_s);
        assert!(!snap_a.comms);

        // B selects Relay => (E+1, S+1, On) and syncs to C.
        let members_b = b.remote.list().unwrap();
        let b_admission = members_b.trusts(&b.key()).unwrap().admission.clone();
        let c_admission = members_b.trusts(&c.key()).unwrap().admission.clone();
        let rev0 = b.remote.relay_choice().revision;
        let mut offer = crate::contract::SpaceRelayOffer {
            space: space.id,
            root: members_b.root().to_string(),
            seq: base_s + 1,
            previous: rev0.clone(),
            owner: b_admission,
            desk_id: c.remote.status_desktop_id(),
            key: c.key(),
            admission: c_admission,
            base: "https://relay.example.com".into(),
            sig: String::new(),
        };
        let mut bytes = b"hotline-space-relay-offer-v1\0".to_vec();
        bytes.extend(serde_json::to_vec(&offer).unwrap());
        offer.sig = URL_SAFE_NO_PAD.encode(c.remote.signing_key().unwrap().sign(&bytes));
        b.remote
            .choose_relay(rev0.as_deref(), Some(&offer))
            .unwrap();
        let snap_b = b.remote.current_snapshot().unwrap();
        assert_eq!(snap_b.epoch, base_e + 1);
        assert_eq!(snap_b.relay_seq, base_s + 1);
        assert_eq!(snap_b.relay.as_ref(), Some(&offer));
        assert!(snap_b.comms);
        assert!(c.remote.accept_peer_snapshot(&snap_b).unwrap());
        assert!(c.desk.test_room().space_comms_on());

        // Dominated rollback must stay Stale and never trigger reconciliation.
        assert_eq!(
            a.remote.accept_snapshot(&base_snap).unwrap_err(),
            list::SnapshotError::Stale
        );
        assert!(!a.remote.accept_peer_snapshot(&base_snap).unwrap());
        assert_eq!(a.remote.current_snapshot().unwrap(), snap_a);

        // Deliver the fork in the chosen order; verify strict verify_snapshot reports Conflict.
        let converged = if order_a_to_b_first {
            assert_eq!(
                b.remote.accept_snapshot(&snap_a).unwrap_err(),
                list::SnapshotError::Conflict
            );
            assert!(b.remote.accept_peer_snapshot(&snap_a).unwrap());
            let rec = b.remote.current_snapshot().unwrap();
            assert!(a.remote.accept_peer_snapshot(&rec).unwrap());
            assert!(c.remote.accept_peer_snapshot(&rec).unwrap());
            rec
        } else {
            assert_eq!(
                a.remote.accept_snapshot(&snap_b).unwrap_err(),
                list::SnapshotError::Conflict
            );
            assert!(a.remote.accept_peer_snapshot(&snap_b).unwrap());
            let rec = a.remote.current_snapshot().unwrap();
            assert!(b.remote.accept_peer_snapshot(&rec).unwrap());
            assert!(c.remote.accept_peer_snapshot(&rec).unwrap());
            rec
        };

        assert!(
            converged.epoch >= base_e + 4,
            "order_a_to_b_first={order_a_to_b_first}: epoch {} < {}",
            converged.epoch,
            base_e + 4
        );
        assert_eq!(converged.relay_seq, base_s + 1);
        assert_eq!(converged.comms_seq, base_c + 3);
        assert_eq!(converged.relay, Some(offer));
        assert!(!converged.comms);

        for node in [&a, &b, &c] {
            assert_eq!(node.remote.current_snapshot().unwrap(), converged);
            assert!(
                !node.desk.test_room().space_comms_on(),
                "order_a_to_b_first={order_a_to_b_first}: comms must be refused"
            );
        }

        // Simulated restart: reopen logs & Remote from disk on all 3 nodes.
        for (node, server) in [(&a, false), (&b, false), (&c, true)] {
            let re_desk =
                Arc::new(Desk::open_with_store(node.root.path(), node.store.clone()).unwrap());
            let re_remote = open(node.root.path(), &re_desk, node.store.clone(), server);
            assert_eq!(re_remote.current_snapshot().unwrap(), converged);
            assert!(
                !re_desk.test_room().space_comms_on(),
                "order_a_to_b_first={order_a_to_b_first}: comms must stay refused after restart"
            );
        }
    }
}

#[tokio::test]
async fn comms_seq_preserves_off_across_relay_churn_restart_and_equal_seq_conflicts() {
    for order_a_to_b_first in [true, false] {
        let (a, space) = founded();
        let b = desk_of(false);
        let c = desk_of(true);
        a.pair(&space, &b).unwrap();
        a.pair(&space, &c).unwrap();
        b.remote.merge_members(a.records()).unwrap();
        c.remote.merge_members(a.records()).unwrap();

        let base_snap = a.remote.ensure_snapshot().unwrap().unwrap();
        assert!(b.remote.accept_peer_snapshot(&base_snap).unwrap());
        fill_v1_to_cap(&a, &space.id);
        fill_v1_to_cap(&b, &space.id);
        let base_e = base_snap.epoch;
        let base_s = base_snap.relay_seq;
        let base_c = base_snap.comms_seq;
        assert!(base_snap.comms);

        // A sets comms Off once => (E+1, S, C+1, Off).
        a.remote.set_space_comms(false).unwrap();
        let snap_a = a.remote.current_snapshot().unwrap();
        assert_eq!(
            (
                snap_a.epoch,
                snap_a.relay_seq,
                snap_a.comms_seq,
                snap_a.comms
            ),
            (base_e + 1, base_s, base_c + 1, false)
        );

        // B selects then clears a Relay (never touching comms) => (E+2, S+2, C, On).
        let members_b = b.remote.list().unwrap();
        let b_admission = members_b.trusts(&b.key()).unwrap().admission.clone();
        let c_admission = members_b.trusts(&c.key()).unwrap().admission.clone();
        let rev0 = b.remote.relay_choice().revision;
        let mut offer = crate::contract::SpaceRelayOffer {
            space: space.id,
            root: members_b.root().to_string(),
            seq: base_s + 1,
            previous: rev0.clone(),
            owner: b_admission,
            desk_id: c.remote.status_desktop_id(),
            key: c.key(),
            admission: c_admission,
            base: "https://relay.example.com".into(),
            sig: String::new(),
        };
        let mut bytes = b"hotline-space-relay-offer-v1\0".to_vec();
        bytes.extend(serde_json::to_vec(&offer).unwrap());
        offer.sig = URL_SAFE_NO_PAD.encode(c.remote.signing_key().unwrap().sign(&bytes));
        b.remote
            .choose_relay(rev0.as_deref(), Some(&offer))
            .unwrap();
        let rev1 = b.remote.relay_choice().revision;
        b.remote.choose_relay(rev1.as_deref(), None).unwrap();
        let snap_b = b.remote.current_snapshot().unwrap();
        assert_eq!(
            (
                snap_b.epoch,
                snap_b.relay_seq,
                snap_b.comms_seq,
                snap_b.comms
            ),
            (base_e + 2, base_s + 2, base_c, true)
        );
        assert_eq!(snap_b.relay, None);

        // Dominated rollback stays Stale.
        assert_eq!(
            a.remote.accept_snapshot(&base_snap).unwrap_err(),
            list::SnapshotError::Stale
        );

        let converged = if order_a_to_b_first {
            assert_eq!(
                b.remote.accept_snapshot(&snap_a).unwrap_err(),
                list::SnapshotError::Conflict
            );
            assert!(b.remote.accept_peer_snapshot(&snap_a).unwrap());
            let rec = b.remote.current_snapshot().unwrap();
            assert!(a.remote.accept_peer_snapshot(&rec).unwrap());
            rec
        } else {
            assert_eq!(
                a.remote.accept_snapshot(&snap_b).unwrap_err(),
                list::SnapshotError::Conflict
            );
            assert!(a.remote.accept_peer_snapshot(&snap_b).unwrap());
            let rec = a.remote.current_snapshot().unwrap();
            assert!(b.remote.accept_peer_snapshot(&rec).unwrap());
            rec
        };
        assert_eq!(
            (
                converged.epoch,
                converged.relay_seq,
                converged.comms_seq,
                converged.relay.as_ref(),
                converged.comms
            ),
            (base_e + 3, base_s + 2, base_c + 1, None, false)
        );
        for node in [&a, &b] {
            let re_desk =
                Arc::new(Desk::open_with_store(node.root.path(), node.store.clone()).unwrap());
            let re_remote = open(node.root.path(), &re_desk, node.store.clone(), false);
            assert_eq!(re_remote.current_snapshot().unwrap(), converged);
            assert!(!re_desk.test_room().space_comms_on());
        }

        // Explicit subsequent On at B bumps to (E+4, S+2, C+2, On) and A accepts cleanly.
        b.remote.set_space_comms(true).unwrap();
        let on_again = b.remote.current_snapshot().unwrap();
        assert_eq!(
            (
                on_again.epoch,
                on_again.relay_seq,
                on_again.comms_seq,
                on_again.comms
            ),
            (base_e + 4, base_s + 2, base_c + 2, true)
        );
        assert!(a.remote.accept_peer_snapshot(&on_again).unwrap());
        assert_eq!(a.remote.current_snapshot().unwrap(), on_again);
    }

    // A later unrelated edit on the On branch cannot win a tied comms revision.
    let (a, space) = founded();
    let b = desk_of(false);
    a.pair(&space, &b).unwrap();
    b.remote.merge_members(a.records()).unwrap();
    let base = a.remote.ensure_snapshot().unwrap().unwrap();
    b.remote.accept_peer_snapshot(&base).unwrap();
    let mut a_off = base.clone();
    a_off.epoch = base.epoch + 1;
    a_off.comms_seq = base.comms_seq + 1;
    a_off.comms = false;
    a_off.signer = a.remote.status_desktop_id();
    let a_off = a.remote.sign_snapshot(a_off).unwrap();
    let mut b_on = base.clone();
    b_on.epoch = base.epoch + 2;
    b_on.comms_seq = base.comms_seq + 1;
    b_on.comms = true;
    b_on.signer = b.remote.status_desktop_id();
    let b_on = b.remote.sign_snapshot(b_on).unwrap();
    a.remote.accept_snapshot(&a_off).unwrap();
    assert!(a.remote.accept_peer_snapshot(&b_on).unwrap());
    let resolved = a.remote.current_snapshot().unwrap();
    assert_eq!(
        (
            resolved.epoch,
            resolved.relay_seq,
            resolved.comms_seq,
            resolved.comms
        ),
        (base.epoch + 3, base.relay_seq, base.comms_seq + 2, false)
    );
}

#[tokio::test]
async fn equal_relay_seq_active_vs_clear_conflict_bumps_relay_seq() {
    let (a, space) = founded();
    let b = desk_of(false);
    let c = desk_of(true);
    a.pair(&space, &b).unwrap();
    a.pair(&space, &c).unwrap();
    b.remote.merge_members(a.records()).unwrap();
    c.remote.merge_members(a.records()).unwrap();
    let base = a.remote.ensure_snapshot().unwrap().unwrap();
    b.remote.accept_peer_snapshot(&base).unwrap();

    let members = a.remote.list().unwrap();
    let mut offer = crate::contract::SpaceRelayOffer {
        space: space.id,
        root: members.root().to_string(),
        seq: 2,
        previous: None,
        owner: members.trusts(&a.key()).unwrap().admission.clone(),
        desk_id: c.remote.status_desktop_id(),
        key: c.key(),
        admission: members.trusts(&c.key()).unwrap().admission.clone(),
        base: "https://relay.example.com".into(),
        sig: String::new(),
    };
    let mut bytes = b"hotline-space-relay-offer-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&offer).unwrap());
    offer.sig = URL_SAFE_NO_PAD.encode(c.remote.signing_key().unwrap().sign(&bytes));

    let mut active = base.clone();
    active.epoch = base.epoch + 1;
    active.relay_seq = 2;
    active.relay = Some(offer);
    active.signer = a.remote.status_desktop_id();
    let active = a.remote.sign_snapshot(active).unwrap();

    let mut cleared = base.clone();
    cleared.epoch = base.epoch + 1;
    cleared.relay_seq = 2;
    cleared.relay = None;
    cleared.signer = b.remote.status_desktop_id();
    let cleared = b.remote.sign_snapshot(cleared).unwrap();

    a.remote.accept_snapshot(&active).unwrap();
    b.remote.accept_snapshot(&cleared).unwrap();
    assert!(a.remote.accept_peer_snapshot(&cleared).unwrap());
    let resolved = a.remote.current_snapshot().unwrap();
    assert_eq!(
        (resolved.epoch, resolved.relay_seq, resolved.relay.as_ref()),
        (base.epoch + 2, 3, None)
    );
    assert!(b.remote.accept_peer_snapshot(&resolved).unwrap());

    // A later removal must be deliverable at the resolved Relay revision.
    a.remote.remove_member(&c.key(), false).unwrap();
    let removed = a.remote.current_snapshot().unwrap();
    assert_eq!(removed.relay_seq, resolved.relay_seq);
    assert!(!removed.members.iter().any(|member| member.key == c.key()));
    assert!(b.remote.accept_peer_snapshot(&removed).unwrap());
    assert_eq!(b.remote.current_snapshot().unwrap(), removed);
}
