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
