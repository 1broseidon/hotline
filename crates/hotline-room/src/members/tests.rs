//! The signatures here are a stand-in the room can compute: a hash of the
//! signing key and the message. Forging one still takes the right key's
//! name, which is all these rules read; the core's tests sign with Ed25519.
use super::*;
use hotline_contract::Space;
use serde_json::Map;
use std::sync::atomic::{AtomicU64, Ordering};

const SPACE: &str = "space";

fn shaped_key(label: &str) -> String {
    // Canonical base64url of 32 bytes ends in a character with two zero bits.
    format!("{}A", &format!("{:x}", Sha256::digest(label))[..42])
}
fn signature(sign_key: &str, message: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(sign_key);
    hash.update(message);
    format!("{:x}{}", hash.finalize(), "A".repeat(22))
}
fn verify(sign_key: &str, message: &[u8], sig: &str) -> bool {
    signature(sign_key, message) == sig
}

#[derive(Clone)]
struct Desk {
    subject: SpaceMemberSubject,
    /// The id of the admission it signs under.
    admission: String,
}
impl Desk {
    fn key(&self) -> &str {
        &self.subject.key
    }
}
fn subject(name: &str, kind: SpaceMemberKind) -> SpaceMemberSubject {
    SpaceMemberSubject {
        id: name.into(),
        key: shaped_key(&format!("noise {name}")),
        sign_key: (kind != SpaceMemberKind::Phone).then(|| shaped_key(&format!("sign {name}"))),
        name: Some(name.into()),
        reach: None,
        kind: Some(kind),
    }
}
fn only_key(subject: &SpaceMemberSubject) -> SpaceMemberSubject {
    SpaceMemberSubject {
        sign_key: None,
        name: None,
        kind: None,
        ..subject.clone()
    }
}

/// One Space's records as its desks sign them.
struct World {
    space: String,
    root: String,
    founder: Desk,
}
fn signed(mut record: SpaceMemberRecord, sign_key: &str) -> (String, SpaceMemberRecord) {
    static NONCE: AtomicU64 = AtomicU64::new(0);
    let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    record
        .ext
        .insert("nonce".into(), format!("{nonce:022}").into());
    record.ext.insert("signerKey".into(), sign_key.into());
    record.sig = "A".repeat(86);
    record.sig = signature(sign_key, &signed_bytes(&record).unwrap());
    (record_id(&record).unwrap(), record)
}
fn root_of(space: &str, name: &str) -> (Desk, SpaceMemberRecord) {
    let subject = subject(name, SpaceMemberKind::Desktop);
    let (id, record) = signed(
        SpaceMemberRecord {
            v: 1,
            space: space.into(),
            record_type: SpaceMemberType::Desk,
            subject: subject.clone(),
            signer: name.into(),
            seq: 0,
            ts: 1,
            ext: Map::new(),
            sig: String::new(),
        },
        subject.sign_key.as_deref().unwrap(),
    );
    (
        Desk {
            subject,
            admission: id,
        },
        record,
    )
}
impl World {
    fn new(space: &str) -> (Self, SpaceMemberRecord) {
        let (founder, record) = root_of(space, "studio");
        let world = Self {
            space: space.into(),
            root: founder.admission.clone(),
            founder,
        };
        (world, record)
    }
    fn sign(
        &self,
        signer: &Desk,
        record_type: SpaceMemberType,
        subject: &SpaceMemberSubject,
        seq: u64,
        ext: Value,
    ) -> (String, SpaceMemberRecord) {
        let mut ext = ext.as_object().unwrap().clone();
        ext.insert("root".into(), self.root.clone().into());
        ext.insert("signerAdmission".into(), signer.admission.clone().into());
        signed(
            SpaceMemberRecord {
                v: 1,
                space: self.space.clone(),
                record_type,
                subject: subject.clone(),
                signer: signer.subject.id.clone(),
                seq,
                // A Space setting's counter never runs past the time it was
                // signed at; every other record keeps the old fixed stamp.
                ts: if record_type == SpaceMemberType::Setting
                    && SpaceSetting::named(&subject.id).is_some()
                {
                    SIGNED_AT
                } else {
                    2
                },
                ext,
                sig: String::new(),
            },
            signer.subject.sign_key.as_deref().unwrap(),
        )
    }
    fn admit(&self, signer: &Desk, name: &str, kind: SpaceMemberKind) -> (Desk, SpaceMemberRecord) {
        self.admit_after(signer, name, kind, &[])
    }
    fn admit_after(
        &self,
        signer: &Desk,
        name: &str,
        kind: SpaceMemberKind,
        after: &[String],
    ) -> (Desk, SpaceMemberRecord) {
        let subject = subject(name, kind);
        let record_type = if kind == SpaceMemberKind::Phone {
            SpaceMemberType::Device
        } else {
            SpaceMemberType::Desk
        };
        let ext = if after.is_empty() {
            json!({})
        } else {
            json!({ "after": after })
        };
        let (id, record) = self.sign(signer, record_type, &subject, 0, ext);
        (
            Desk {
                subject,
                admission: id,
            },
            record,
        )
    }
    fn remove(&self, signer: &Desk, gone: &Desk, keeps: &[String]) -> (String, SpaceMemberRecord) {
        self.sign(
            signer,
            SpaceMemberType::Remove,
            &only_key(&gone.subject),
            0,
            json!({ "keeps": keeps }),
        )
    }
    fn comms(&self, signer: &Desk, seq: u64, on: bool) -> SpaceMemberRecord {
        let subject = SpaceMemberSubject {
            id: COMMS.into(),
            key: String::new(),
            sign_key: None,
            name: None,
            reach: None,
            kind: None,
        };
        self.sign(
            signer,
            SpaceMemberType::Setting,
            &subject,
            seq,
            json!({ "on": on }),
        )
        .1
    }
    fn evaluate(&self, records: &[SpaceMemberRecord]) -> Members {
        evaluate(&self.space, &self.root, records, &verify)
    }
}
fn names(members: &[Member]) -> Vec<&str> {
    let mut names: Vec<&str> = members.iter().map(|m| m.subject.id.as_str()).collect();
    names.sort_unstable();
    names
}
fn in_space(members: &Members) -> Vec<&str> {
    let mut all = names(&members.desks);
    all.extend(names(&members.devices));
    all
}

use SpaceMemberKind::{Desktop, Phone, Server};

#[test]
fn the_signed_bytes_sort_keys_leave_out_what_is_absent_and_read_back_as_the_record() {
    let (world, root) = World::new(SPACE);
    let (_, mut record) = world.admit(&world.founder, "mini", Server);
    record
        .ext
        .insert("zeta".into(), json!({"b": 1, "a": [true, "é\n"]}));
    let bytes = signed_bytes(&record).unwrap();
    let json = std::str::from_utf8(&bytes[TAG.len()..]).unwrap();
    assert!(bytes.starts_with(b"hotline-space-record-v1\0"));
    assert!(json.starts_with(r#"{"ext":{"nonce":"#), "{json}");
    assert!(
        json.contains(r#""zeta":{"a":[true,"é\n"],"b":1}"#),
        "{json}"
    );
    assert!(!json.contains("null") && !json.contains("reach") && !json.contains("sig\""));
    assert!(!json.contains(' '));
    // The same bytes after a trip through the wire's JSON, whatever order
    // its keys arrive in.
    let written = serde_json::to_value(&record).unwrap();
    let wire: Map<String, Value> = written
        .as_object()
        .unwrap()
        .iter()
        .rev()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let read: SpaceMemberRecord = serde_json::from_value(Value::Object(wire)).unwrap();
    assert_eq!(signed_bytes(&read).unwrap(), bytes);
    assert_eq!(record_id(&read), record_id(&record));
    assert_ne!(record_id(&root), record_id(&record));

    for unsignable in [json!(null), json!(1.5), json!({"deep": [null]})] {
        let mut odd = record.clone();
        odd.ext.insert("odd".into(), unsignable);
        assert!(signed_bytes(&odd).is_none());
    }
    let mut long = record.clone();
    long.ext
        .insert("long".into(), "x".repeat(RECORD_BYTES_MAX).into());
    assert!(signed_bytes(&long).is_none());
}

#[test]
fn a_forged_or_altered_record_is_not_in_the_list() {
    let (world, root) = World::new(SPACE);
    let (mini, admission) = world.admit(&world.founder, "mini", Desktop);
    // Signed by a key that is not the founder's, under the founder's name.
    let thief = subject("thief", Desktop);
    let (_, mut forged) = world.admit(&world.founder, "thief", Desktop);
    forged.sig = signature(
        thief.sign_key.as_deref().unwrap(),
        &signed_bytes(&forged).unwrap(),
    );
    // Naming its own key as the signer's does not help: the founder's
    // admission says which key the founder signs with.
    let (_, mut own_key) = world.admit(&world.founder, "thief", Desktop);
    own_key
        .ext
        .insert("signerKey".into(), thief.sign_key.clone().unwrap().into());
    own_key.sig = signature(
        thief.sign_key.as_deref().unwrap(),
        &signed_bytes(&own_key).unwrap(),
    );
    // A true record with one field changed after signing.
    let mut renamed = admission.clone();
    renamed.subject.kind = Some(Server);
    let mut rekeyed = admission.clone();
    rekeyed.subject.key = thief.key.clone();

    let members = world.evaluate(&[root, forged, own_key, renamed, rekeyed, admission]);
    assert_eq!(names(&members.desks), ["mini", "studio"]);
    assert_eq!(members.records().len(), 2);
    assert_eq!(members.trusts(mini.key()).unwrap().kind, Desktop);
    assert!(members.trusts(&thief.key).is_none());
}

#[test]
fn a_record_of_another_space_another_root_or_another_format_is_not_in_the_list() {
    let (world, root) = World::new(SPACE);
    let (_, mini) = world.admit(&world.founder, "mini", Desktop);
    // The same founder key founding the same Space id again is a second
    // root, and so a different Space: nothing under it is taken.
    let (other, other_root) = World::new(SPACE);
    assert_ne!(other.root, world.root);
    let (_, other_desk) = other.admit(&other.founder, "laptop", Desktop);
    // A true record of another Space id.
    let (elsewhere, elsewhere_root) = World::new("elsewhere");
    let (_, elsewhere_desk) = elsewhere.admit(&elsewhere.founder, "tower", Desktop);
    let mut next_format = world.admit(&world.founder, "next", Desktop).1;
    next_format.v = 2;
    let (_, next_format) = signed(
        next_format,
        world.founder.subject.sign_key.as_deref().unwrap(),
    );
    let mut addressed = world.admit(&world.founder, "addressed", Desktop).1;
    addressed.subject.reach = Some(vec!["https://desk.example".into()]);
    let (_, addressed) = signed(
        addressed,
        world.founder.subject.sign_key.as_deref().unwrap(),
    );

    let members = world.evaluate(&[
        root,
        mini,
        other_root,
        other_desk,
        elsewhere_root,
        elsewhere_desk,
        next_format,
        addressed,
    ]);
    assert_eq!(names(&members.desks), ["mini", "studio"]);
    assert_eq!(members.records().len(), 2);
}

#[test]
fn only_a_desktop_signs_for_others_and_a_server_signs_only_its_own_leaving() {
    let (world, root) = World::new(SPACE);
    let (server, server_in) = world.admit(&world.founder, "server", Server);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (phone, phone_in) = world.admit(&mini, "phone", Phone);
    let (_, by_server) = world.admit(&server, "friend", Desktop);
    let (_, server_removes) = world.remove(&server, &mini, &[]);
    let server_sets = world.comms(&server, 9, false);
    let base = vec![
        root,
        server_in,
        mini_in,
        phone_in,
        by_server,
        server_removes,
        server_sets,
    ];

    let members = world.evaluate(&base);
    assert_eq!(names(&members.desks), ["mini", "server", "studio"]);
    assert_eq!(names(&members.devices), ["phone"]);
    assert!(members.comms);
    assert_eq!(members.records().len(), 4);
    assert_eq!(members.trusts(server.key()).unwrap().kind, Server);
    assert_eq!(members.trusts(phone.key()).unwrap().kind, Phone);
    assert_eq!(members.trusts(mini.key()).unwrap().kind, Desktop);

    let (_, leaves) = world.remove(&server, &server, &[]);
    let mut left = base;
    left.push(leaves);
    let members = world.evaluate(&left);
    assert_eq!(names(&members.desks), ["mini", "studio"]);
    assert_eq!(members.removed, [server.key().to_string()]);
}

fn permutations(items: &[usize]) -> Vec<Vec<usize>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut all = Vec::new();
    for index in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(index);
        for mut tail in permutations(&rest) {
            tail.insert(0, first);
            all.push(tail);
        }
    }
    all
}

/// A desk of a real room that has joined `world`'s Space.
fn desk_log(root: &std::path::Path, name: &str, space: &Space) -> Log {
    let log = Log::open(root.join(name));
    spaces::join(&log, space).unwrap();
    log
}

#[test]
fn every_order_of_arrival_reaches_the_same_list() {
    let dir = tempfile::tempdir().unwrap();
    let space = spaces::ensure(&Log::open(dir.path().join("studio"))).unwrap();
    let (world, root) = World::new(&space.id);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (laptop, laptop_in) = world.admit(&mini, "laptop", Desktop);
    let (_, phone_in) = world.admit(&laptop, "phone", Phone);
    let (_, mini_out) = world.remove(
        &world.founder,
        &mini,
        std::slice::from_ref(&laptop.admission),
    );
    let off = world.comms(&laptop, 1, false);
    let records = [mini_in, laptop_in, phone_in, mini_out, off];

    let mut seen = BTreeSet::new();
    for (round, order) in permutations(&[0, 1, 2, 3, 4]).into_iter().enumerate() {
        let log = desk_log(dir.path(), &format!("desk-{round}"), &space);
        found(&log, &root, &verify).unwrap();
        // One record a message, each sent again until nothing new is kept:
        // a record whose signer is not known yet is dropped, not held.
        let mut dropped_once = false;
        loop {
            let mut stored = false;
            for index in &order {
                let change = merge(
                    &log,
                    world.founder.key(),
                    vec![records[*index].clone()],
                    &verify,
                )
                .unwrap();
                stored |= change.stored;
                dropped_once |= change.dropped == 1;
            }
            if !stored {
                break;
            }
        }
        if order[0] == 2 {
            assert!(dropped_once, "a phone before its admitter is dropped");
        }
        let members = members(&log, &verify).unwrap().unwrap();
        assert_eq!(
            in_space(&members),
            ["laptop", "studio", "phone"],
            "{order:?}"
        );
        assert!(!members.comms);
        assert_eq!(members.removed, [mini.key().to_string()]);
        seen.insert(digest(&log).unwrap());
        // The pure function agrees, with the records in that order.
        let mut ordered = vec![root.clone()];
        ordered.extend(order.iter().map(|index| records[*index].clone()));
        assert_eq!(world.evaluate(&ordered), members);
    }
    assert_eq!(seen.len(), 1);
}

#[test]
fn a_removal_beats_an_admission_whichever_arrives_first_and_only_a_new_admission_naming_it_returns()
{
    let (world, root) = World::new(SPACE);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (laptop, laptop_in) = world.admit(&world.founder, "laptop", Desktop);
    let (removal, mini_out) = world.remove(&world.founder, &mini, &[]);
    for records in [
        vec![root.clone(), mini_in.clone(), mini_out.clone()],
        vec![mini_out.clone(), mini_in.clone(), root.clone()],
    ] {
        let members = world.evaluate(&records);
        assert_eq!(names(&members.desks), ["studio"]);
        assert_eq!(members.removed, [mini.key().to_string()]);
    }
    // The old admission again, and a second one that does not name the
    // removal, from a desk that never heard of it: mini stays out.
    let (_, unaware) = world.admit(&laptop, "mini", Desktop);
    let stale = vec![root, laptop_in, mini_in.clone(), mini_out, mini_in, unaware];
    let members = world.evaluate(&stale);
    assert_eq!(names(&members.desks), ["laptop", "studio"]);
    assert_eq!(
        members.removals_of(mini.key()),
        std::slice::from_ref(&removal)
    );

    // A fresh pairing names the removal. A second removal the new admission
    // does not name puts it out again.
    let (again, back_in) = world.admit_after(&laptop, "mini", Desktop, &[removal]);
    let mut returned = stale;
    returned.push(back_in);
    let members = world.evaluate(&returned);
    assert_eq!(names(&members.desks), ["laptop", "mini", "studio"]);
    assert_eq!(
        members.trusts(mini.key()).unwrap().admission,
        again.admission
    );
    assert_eq!(members.removed, [] as [String; 0]);
    returned.push(world.remove(&laptop, &mini, &[]).1);
    assert_eq!(
        names(&world.evaluate(&returned).desks),
        ["laptop", "studio"]
    );
}

#[test]
fn a_stale_list_merged_after_a_removal_brings_nobody_back() {
    let dir = tempfile::tempdir().unwrap();
    let space = spaces::ensure(&Log::open(dir.path().join("first"))).unwrap();
    let (world, root) = World::new(&space.id);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (_, phone_in) = world.admit(&mini, "phone", Phone);
    let old_list = vec![root.clone(), mini_in, phone_in];
    let log = desk_log(dir.path(), "studio", &space);
    found(&log, &root, &verify).unwrap();
    let me = world.founder.key();
    let change = merge(&log, me, old_list.clone(), &verify).unwrap();
    assert_eq!(names(&change.desks), ["mini"]);
    assert_eq!(names(&change.devices), ["phone"]);

    let change = merge(
        &log,
        me,
        vec![world.remove(&world.founder, &mini, &[]).1],
        &verify,
    )
    .unwrap();
    assert_eq!(
        change.removed.len(),
        2,
        "the phone it admitted goes with it"
    );
    assert!(!change.removed_self);
    let after = digest(&log).unwrap();
    let change = merge(&log, me, old_list, &verify).unwrap();
    assert_eq!(change, Change::default());
    assert_eq!(digest(&log).unwrap(), after);
    assert_eq!(
        in_space(&members(&log, &verify).unwrap().unwrap()),
        ["studio"]
    );
    assert!(trusts(&log, me, mini.key(), &verify).is_none());
    assert_eq!(trusts(&log, me, me, &verify).unwrap().kind, Desktop);
}

#[test]
fn a_removal_keeps_only_what_it_lists_and_a_compromised_desk_takes_all_it_admitted_with_it() {
    let (world, root) = World::new(SPACE);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (laptop, laptop_in) = world.admit(&mini, "laptop", Desktop);
    let (_, phone_in) = world.admit(&laptop, "phone", Phone);
    let (_, tower_in) = world.admit(&mini, "tower", Server);
    let quiet = world.comms(&mini, 1, false);
    let base = vec![root, mini_in, laptop_in, phone_in, tower_in, quiet];
    let members = world.evaluate(&base);
    assert_eq!(
        in_space(&members),
        ["laptop", "mini", "studio", "tower", "phone"]
    );
    assert!(!members.comms);

    // Kept: everything mini signed stays, its setting too.
    let keeps = members.keeps(mini.key());
    assert_eq!(keeps.len(), 3);
    assert_eq!(
        names(&members.falls_out(mini.key(), &keeps)),
        [] as [&str; 0]
    );
    let mut kept = base.clone();
    kept.push(world.remove(&world.founder, &mini, &keeps).1);
    let after = world.evaluate(&kept);
    assert_eq!(in_space(&after), ["laptop", "studio", "tower", "phone"]);
    assert!(!after.comms);
    // What mini signs after that is in no removal's keeps.
    kept.push(world.admit(&mini, "late", Desktop).1);
    assert_eq!(
        in_space(&world.evaluate(&kept)),
        ["laptop", "studio", "tower", "phone"]
    );

    // Lost or compromised: the dialog's list is what then happens, down to
    // the phone a desk it admitted had admitted.
    assert_eq!(
        names(&members.falls_out(mini.key(), &[])),
        ["laptop", "phone", "tower"]
    );
    let mut cut = base.clone();
    cut.push(world.remove(&world.founder, &mini, &[]).1);
    let after = world.evaluate(&cut);
    assert_eq!(in_space(&after), ["studio"]);
    assert!(after.comms, "its setting goes with it");

    // Two desks removed mini, one keeping the laptop and one not: every
    // removal has to keep a record for it to hold.
    let mut twice = base;
    twice.push(world.remove(&world.founder, &mini, &keeps).1);
    twice.push(world.remove(&laptop, &mini, &[]).1);
    assert_eq!(in_space(&world.evaluate(&twice)), ["studio"]);
}

#[test]
fn a_removed_desk_cannot_keep_itself_or_come_back_by_its_own_hand() {
    let (world, root) = World::new(SPACE);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (removal, mini_out) = world.remove(&world.founder, &mini, &[]);
    // Mini admits itself again naming the removal, admits a friend, and
    // removes itself keeping both.
    let (again, back_in) = world.admit_after(&mini, "mini", Desktop, &[removal]);
    let (friend, friend_in) = world.admit(&mini, "friend", Desktop);
    let (_, own_removal) = world.remove(&mini, &mini, &[again.admission, friend.admission]);
    let records = vec![root, mini_in, mini_out, back_in, friend_in, own_removal];
    let members = world.evaluate(&records);
    assert_eq!(in_space(&members), ["studio"]);
    // Its removals still count: the chain is judged ignoring removals, so
    // a stolen desk can break a Space up but not stay in it.
    let mut spite = records;
    spite.push(world.remove(&mini, &world.founder, &[]).1);
    let members = world.evaluate(&spite);
    assert_eq!(in_space(&members), [] as [&str; 0]);
    assert_eq!(members.removed.len(), 2);
}

#[test]
fn the_comms_switch_is_on_until_the_highest_counter_says_off_and_a_tie_is_off() {
    let (world, root) = World::new(SPACE);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let mut records = vec![root, mini_in];
    assert!(world.evaluate(&records).comms);
    assert_eq!(world.evaluate(&records).next_seq(COMMS), Some(1));
    records.push(world.comms(&mini, 1, false));
    assert!(!world.evaluate(&records).comms);
    // A later time on a lower counter decides nothing.
    let mut late = world.comms(&world.founder, 0, true);
    late.ts = i64::MAX;
    records.push(signed(late, world.founder.subject.sign_key.as_deref().unwrap()).1);
    assert!(!world.evaluate(&records).comms);
    records.push(world.comms(&world.founder, 2, true));
    assert!(world.evaluate(&records).comms);
    assert_eq!(world.evaluate(&records).next_seq(COMMS), Some(3));
    // Two desks both said "on" at the same counter: off.
    records.push(world.comms(&mini, 2, true));
    assert!(!world.evaluate(&records).comms);
    let mut odd = world.comms(&mini, 5, true);
    odd.ext.insert("on".into(), "yes".into());
    records.push(signed(odd, mini.subject.sign_key.as_deref().unwrap()).1);
    assert!(!world.evaluate(&records).comms, "anything but true is off");
    records.push(world.comms(&mini, u64::MAX, true));
    assert_eq!(world.evaluate(&records).next_seq(COMMS), None);
}

#[test]
fn a_desk_is_in_a_space_only_by_founding_it_or_by_its_own_pairing() {
    let dir = tempfile::tempdir().unwrap();
    let space = spaces::ensure(&Log::open(dir.path().join("first"))).unwrap();
    let (world, root) = World::new(&space.id);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (_, laptop_in) = world.admit(&world.founder, "laptop", Desktop);
    let list = vec![root.clone(), mini_in.clone(), laptop_in.clone()];

    // Records naming a desk that never paired, handed to it: nothing.
    let log = desk_log(dir.path(), "mini", &space);
    assert_eq!(
        merge(&log, mini.key(), list.clone(), &verify).unwrap_err(),
        NOT_IN_SPACE
    );
    assert!(members(&log, &verify).unwrap().is_none());
    assert!(digest(&log).is_none());
    assert!(trusts(&log, mini.key(), world.founder.key(), &verify).is_none());
    // A server cannot found, and nobody founds on another desk's record.
    let (_, server_root) = {
        let subject = subject("mini", Server);
        signed(
            SpaceMemberRecord {
                subject: subject.clone(),
                signer: "mini".into(),
                ..root.clone()
            },
            subject.sign_key.as_deref().unwrap(),
        )
    };
    assert!(found(&log, &server_root, &verify).is_err());
    assert!(found(&log, &mini_in, &verify).is_err());

    // Its own pairing: the list must admit this desk as it is, under the
    // root the pairing stated.
    let without_me = vec![root, laptop_in];
    assert!(join(&log, &mini.subject, &world.root, without_me, &verify).is_err());
    let mut other_key = mini.subject.clone();
    other_key.sign_key = Some(shaped_key("another signing key"));
    assert!(join(&log, &other_key, &world.root, list.clone(), &verify).is_err());
    let wrong_root = "0".repeat(64);
    assert!(join(&log, &mini.subject, &wrong_root, list.clone(), &verify).is_err());
    assert!(
        members(&log, &verify).unwrap().is_none(),
        "a refused join pins nothing"
    );

    let change = join(&log, &mini.subject, &world.root, list, &verify).unwrap();
    assert_eq!(names(&change.desks), ["laptop", "mini", "studio"]);
    assert!(change.stored);
    assert_eq!(
        trusts(&log, mini.key(), world.founder.key(), &verify)
            .unwrap()
            .kind,
        Desktop
    );

    // One root a Space: the same Space id under another root is refused,
    // by a join, a found and a merge alike.
    let (other, other_root) = World::new(&space.id);
    let (_, other_mini) = other.admit(&other.founder, "mini", Desktop);
    let other_list = vec![other_root.clone(), other_mini];
    assert_eq!(
        join(
            &log,
            &mini.subject,
            &other.root,
            other_list.clone(),
            &verify
        )
        .unwrap_err(),
        OTHER_ROOT
    );
    assert_eq!(found(&log, &other_root, &verify).unwrap_err(), OTHER_ROOT);
    let change = merge(&log, mini.key(), other_list, &verify).unwrap();
    assert_eq!((change.stored, change.dropped), (false, 2));
}

#[test]
fn a_desk_that_sees_its_own_key_removed_is_told_and_merges_nothing_more() {
    let dir = tempfile::tempdir().unwrap();
    let space = spaces::ensure(&Log::open(dir.path().join("first"))).unwrap();
    let (world, root) = World::new(&space.id);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let log = desk_log(dir.path(), "mini", &space);
    join(
        &log,
        &mini.subject,
        &world.root,
        vec![root, mini_in],
        &verify,
    )
    .unwrap();

    let (removal, mini_out) = world.remove(&world.founder, &mini, &[]);
    let change = merge(&log, mini.key(), vec![mini_out], &verify).unwrap();
    assert!(change.removed_self);
    assert_eq!(change.removed, [mini.key().to_string()]);
    // An admission naming the removal, handed over by sync and not by a
    // pairing, does not put this desk back.
    let (_, back_in) = world.admit_after(&world.founder, "mini", Desktop, &[removal]);
    assert_eq!(
        merge(&log, mini.key(), vec![back_in.clone()], &verify).unwrap_err(),
        NOT_IN_SPACE
    );
    // Removed, it trusts nobody by this list, the remover included.
    assert!(trusts(&log, mini.key(), world.founder.key(), &verify).is_none());
    assert!(trusts(&log, mini.key(), mini.key(), &verify).is_none());
    // The pairing itself does.
    let change = join(&log, &mini.subject, &world.root, vec![back_in], &verify).unwrap();
    assert_eq!(names(&change.desks), ["mini"]);
    assert!(trusts(&log, mini.key(), world.founder.key(), &verify).is_some());
}

#[test]
fn the_list_is_the_same_after_a_restart_and_gone_after_leaving_the_space() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("studio");
    let log = Log::open(&path);
    let space = spaces::ensure(&log).unwrap();
    let (world, root) = World::new(&space.id);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Server);
    found(&log, &root, &verify).unwrap();
    found(&log, &root, &verify).unwrap();
    let me = world.founder.key();
    merge(
        &log,
        me,
        vec![mini_in.clone(), world.comms(&world.founder, 1, false)],
        &verify,
    )
    .unwrap();
    let before = members(&log, &verify).unwrap().unwrap();
    let digest_before = digest(&log).unwrap();
    assert_eq!(before.records().len(), 3);
    assert_eq!(before.log().len(), 3);
    assert_eq!(before.root(), world.root);

    let reopened = Log::open(&path);
    assert_eq!(members(&reopened, &verify).unwrap().unwrap(), before);
    assert_eq!(digest(&reopened).unwrap(), digest_before);
    assert_eq!(
        trusts(&reopened, me, mini.key(), &verify).unwrap().kind,
        Server
    );

    // A stored record altered on disk is not read.
    let mut altered = serde_json::to_value(&mini_in).unwrap();
    altered["subject"]["kind"] = "desktop".into();
    let id = event_id(&record_id(&mini_in).unwrap());
    reopened
        .append(
            &StreamId::Room,
            &json!({"id": id, "kind": KIND, "record": altered}),
        )
        .unwrap();
    assert!(trusts(&reopened, me, mini.key(), &verify).is_none());

    // Leaving drops the records; another Space starts with none of them,
    // and coming back to the old one takes a pairing, under the same root.
    spaces::leave(&reopened, &space.id).unwrap();
    assert!(members(&reopened, &verify).unwrap().is_none());
    let next = spaces::ensure(&reopened).unwrap();
    assert_ne!(next.id, space.id);
    assert!(members(&reopened, &verify).unwrap().is_none());
    assert_eq!(
        merge(&reopened, me, vec![mini_in], &verify).unwrap_err(),
        NOT_IN_SPACE
    );
    spaces::leave(&reopened, &next.id).unwrap();
    spaces::join(&reopened, &space).unwrap();
    let back = members(&reopened, &verify).unwrap().unwrap();
    assert!(back.records().is_empty() && back.desks.is_empty());
    let (_, other_root) = World::new(&space.id);
    assert_eq!(
        found(&reopened, &other_root, &verify).unwrap_err(),
        OTHER_ROOT
    );
}

#[test]
fn a_full_space_admits_no_more_and_a_full_list_still_takes_a_removal() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::open(dir.path().join("studio"));
    let space = spaces::ensure(&log).unwrap();
    let (world, root) = World::new(&space.id);
    found(&log, &root, &verify).unwrap();
    let me = world.founder.key();
    let mut desks = Vec::new();
    for index in 1..DESKS_MAX {
        let (desk, record) = world.admit(&world.founder, &format!("desk-{index}"), Server);
        desks.push(record);
        if index == 1 {
            merge(
                &log,
                me,
                vec![world.admit(&world.founder, "phone", Phone).1],
                &verify,
            )
            .unwrap();
            assert!(has_room(&members(&log, &verify).unwrap().unwrap(), Server).is_ok());
            drop(desk);
        }
    }
    merge(&log, me, desks, &verify).unwrap();
    let full = members(&log, &verify).unwrap().unwrap();
    assert_eq!(full.desks.len(), DESKS_MAX);
    assert_eq!(has_room(&full, Desktop).unwrap_err(), FULL);
    assert_eq!(has_room(&full, Server).unwrap_err(), FULL);
    assert!(has_room(&full, Phone).is_ok());

    // Fill the list with settings, then hand over one more with a removal.
    let filler: Vec<_> = (0..RECORDS_MAX - full.records().len())
        .map(|seq| world.comms(&world.founder, seq as u64 + 1, true))
        .collect();
    assert!(!merge(&log, me, filler, &verify).unwrap().full);
    let (_, phone_out) = world.remove(
        &world.founder,
        &Desk {
            subject: subject("phone", Phone),
            admission: String::new(),
        },
        &[],
    );
    let over = vec![world.comms(&world.founder, 0, false), phone_out];
    let change = merge(&log, me, over, &verify).unwrap();
    assert!(change.full && change.stored);
    assert_eq!(change.removed.len(), 1);
    assert_eq!(change.dropped, 1);
    let members = members(&log, &verify).unwrap().unwrap();
    assert_eq!(names(&members.devices), [] as [&str; 0]);
    assert_eq!(members.records().len(), RECORDS_MAX + 1);

    // A2/A4: the settings the Space keeps have room of their own, so a
    // list full of admissions and settings still takes a change of name.
    let name = SpaceMemberSubject {
        id: SpaceSetting::PersonName.key().into(),
        key: String::new(),
        sign_key: None,
        name: None,
        reach: None,
        kind: None,
    };
    let (_, renamed) = world.sign(
        &world.founder,
        SpaceMemberType::Setting,
        &name,
        1,
        json!({"value": "Sam"}),
    );
    let change = merge(&log, me, vec![renamed], &verify).unwrap();
    assert!(change.stored && !change.full, "{change:?}");
    assert_eq!(
        super::members(&log, &verify).unwrap().unwrap().settings[&SpaceSetting::PersonName],
        Some(json!("Sam"))
    );
}

/// Security review of the diff, B3: a desktop member signs a full quota of
/// removals of keys nobody holds. Its own removal is still stored, on a
/// desk that hears both at once and on one already full.
#[test]
fn a_member_that_fills_the_list_with_removals_can_still_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::open(dir.path().join("studio"));
    let space = spaces::ensure(&log).unwrap();
    let (world, root) = World::new(&space.id);
    found(&log, &root, &verify).unwrap();
    let me = world.founder.key();
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    merge(&log, me, vec![mini_in], &verify).unwrap();
    let (server, server_in) = world.admit(&world.founder, "server", Server);
    merge(&log, me, vec![server_in], &verify).unwrap();
    let junk: Vec<SpaceMemberRecord> = (0..REMOVALS_MAX)
        .map(|index| {
            let nobody = Desk {
                subject: subject(&format!("nobody-{index}"), Server),
                admission: String::new(),
            };
            world.remove(&mini, &nobody, &[]).1
        })
        .collect();
    let filled = merge(&log, me, junk, &verify).unwrap();
    assert!(filled.stored && !filled.full);
    // One more removal of a key nobody holds finds no room.
    let nobody = Desk {
        subject: subject("one-more", Server),
        admission: String::new(),
    };
    let refused = merge(&log, me, vec![world.remove(&mini, &nobody, &[]).1], &verify).unwrap();
    assert!(refused.full && !refused.stored);
    // The removal of the desk that signed them is taken all the same.
    let (_, mini_out) = world.remove(&world.founder, &mini, &[]);
    let change = merge(&log, me, vec![mini_out], &verify).unwrap();
    assert!(change.stored && !change.full, "{change:?}");
    assert_eq!(change.removed, [mini.key().to_string()]);
    assert!(trusts(&log, me, mini.key(), &verify).is_none());
    let (_, server_out) = world.remove(&world.founder, &server, &[]);
    let second = merge(&log, me, vec![server_out], &verify).unwrap();
    assert!(second.stored && !second.full, "{second:?}");
    assert_eq!(second.removed, [server.key().to_string()]);
}

#[test]
fn a_setting_is_the_comms_switch_and_a_key_has_one_spelling() {
    let (world, root) = World::new(SPACE);
    // Any other setting id is no record: it could only fill the list.
    let mut other = world.comms(&world.founder, 1, false);
    other.subject.id = "anything".into();
    let (_, other) = signed(other, world.founder.subject.sign_key.as_deref().unwrap());
    let members = world.evaluate(&[root.clone(), other]);
    assert!(members.comms);
    assert_eq!(members.records().len(), 1);
    // The same 32 bytes spelt with another last character are not a key.
    let mut alias = subject("mini", Server);
    assert!(alias.key.ends_with('A'));
    alias.key.replace_range(42.., "B");
    let (_, admitted) = world.sign(&world.founder, SpaceMemberType::Desk, &alias, 0, json!({}));
    let members = world.evaluate(&[root, admitted]);
    assert_eq!(names(&members.desks), ["studio"]);
}

/// Security review of the diff, B2: a desk that founded a list nobody else
/// was ever a desk of is not held to that root after it leaves, so it can
/// be added from the desk that founded the Space's other root. A list that
/// admitted another desk keeps its pin
/// (`the_list_is_the_same_after_a_restart_and_gone_after_leaving_the_space`).
#[test]
fn leaving_a_list_only_this_desk_was_ever_in_drops_its_root() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::open(dir.path().join("mini"));
    let space = spaces::ensure(&log).unwrap();
    let (mine, own_root) = root_of(&space.id, "mini");
    found(&log, &own_root, &verify).unwrap();
    // A phone is not a desk: the list is still this desk's alone.
    let alone = World {
        space: space.id.clone(),
        root: mine.admission.clone(),
        founder: mine.clone(),
    };
    let phone = alone.admit(&mine, "phone", Phone).1;
    merge(&log, mine.key(), vec![phone], &verify).unwrap();
    spaces::leave(&log, &space.id).unwrap();
    spaces::join(&log, &space).unwrap();
    assert!(
        members(&log, &verify).unwrap().is_none(),
        "no root is pinned"
    );

    // Studio's list for the same Space id now takes it.
    let (world, root) = World::new(&space.id);
    let (_, admitted) = world.sign(
        &world.founder,
        SpaceMemberType::Desk,
        &mine.subject,
        0,
        json!({}),
    );
    let change = join(
        &log,
        &mine.subject,
        &world.root,
        vec![root, admitted],
        &verify,
    )
    .unwrap();
    assert_eq!(names(&change.desks), ["mini", "studio"]);
    assert_eq!(members(&log, &verify).unwrap().unwrap().root(), world.root);
}

impl World {
    /// `signer`'s change to the Space setting `setting`: `value`, or the
    /// setting cleared.
    fn set(
        &self,
        signer: &Desk,
        setting: SpaceSetting,
        seq: u64,
        value: Option<Value>,
    ) -> (String, SpaceMemberRecord) {
        let subject = SpaceMemberSubject {
            id: setting.key().into(),
            key: String::new(),
            sign_key: None,
            name: None,
            reach: None,
            kind: None,
        };
        let ext = value.map_or_else(|| json!({}), |value| json!({ "value": value }));
        self.sign(signer, SpaceMemberType::Setting, &subject, seq, ext)
    }
}

/// When the tests' Space setting records say they were signed, in
/// milliseconds: in the past, and far above any counter they carry.
const SIGNED_AT: i64 = 1_700_000_000_000;

fn held(members: &Members, setting: SpaceSetting) -> Option<Option<Value>> {
    members.settings.get(&setting).cloned()
}

/// B1, B6, B7: every order the changes arrive in reaches one value for each
/// setting. Two desks that changed one setting apart settle on one of their
/// values, never a default; two that changed different settings apart keep
/// both; a clear is a change like any other.
#[test]
fn space_settings_reach_one_value_in_every_order_and_a_tie_picks_a_value() {
    let dir = tempfile::tempdir().unwrap();
    let space = spaces::ensure(&Log::open(dir.path().join("studio"))).unwrap();
    let (world, root) = World::new(&space.id);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (_, studio_name) = world.set(
        &world.founder,
        SpaceSetting::PersonName,
        1,
        Some(json!("Sam")),
    );
    let (_, mini_name) = world.set(&mini, SpaceSetting::PersonName, 1, Some(json!("Samantha")));
    let (_, mini_accent) = world.set(&mini, SpaceSetting::Accent, 1, Some(json!("teal")));
    let (_, studio_hours) = world.set(
        &world.founder,
        SpaceSetting::ChapterIdleHours,
        1,
        Some(json!(4)),
    );
    let (_, mini_clears) = world.set(&mini, SpaceSetting::ChapterIdleHours, 2, None);
    let records = [
        mini_in,
        studio_name,
        mini_name,
        mini_accent,
        studio_hours,
        mini_clears,
    ];

    let mut seen = BTreeSet::new();
    let mut values = BTreeSet::new();
    for (round, order) in permutations(&[0, 1, 2, 3, 4, 5])
        .into_iter()
        .enumerate()
        .step_by(7)
    {
        let log = desk_log(dir.path(), &format!("desk-{round}"), &space);
        found(&log, &root, &verify).unwrap();
        loop {
            let mut stored = false;
            for index in &order {
                let change = merge(
                    &log,
                    world.founder.key(),
                    vec![records[*index].clone()],
                    &verify,
                )
                .unwrap();
                stored |= change.stored;
            }
            if !stored {
                break;
            }
        }
        let members = members(&log, &verify).unwrap().unwrap();
        let name = held(&members, SpaceSetting::PersonName).unwrap().unwrap();
        assert!(name == json!("Sam") || name == json!("Samantha"), "{name}");
        assert_eq!(
            held(&members, SpaceSetting::Accent),
            Some(Some(json!("teal")))
        );
        assert_eq!(held(&members, SpaceSetting::ChapterIdleHours), Some(None));
        assert_eq!(held(&members, SpaceSetting::InboxKeepDays), None);
        values.insert(name.to_string());
        seen.insert(digest(&log).unwrap());
        let mut ordered = vec![root.clone()];
        ordered.extend(order.iter().map(|index| records[*index].clone()));
        assert_eq!(world.evaluate(&ordered), members, "{order:?}");
    }
    assert_eq!(seen.len(), 1, "every desk holds the same records");
    assert_eq!(values.len(), 1, "the tie went the same way on every desk");
}

/// B11: a setting changed again and again keeps one record a desk, so the
/// list does not grow with changes, and the replaced record leaves the
/// stream; a desk that hears only the last change holds what one that
/// heard every change does.
#[test]
fn a_desks_later_change_replaces_its_earlier_record_and_the_list_does_not_grow() {
    let dir = tempfile::tempdir().unwrap();
    let space = spaces::ensure(&Log::open(dir.path().join("studio"))).unwrap();
    let (world, root) = World::new(&space.id);
    let every = desk_log(dir.path(), "every", &space);
    let last = desk_log(dir.path(), "last", &space);
    found(&every, &root, &verify).unwrap();
    found(&last, &root, &verify).unwrap();
    let mut newest = None;
    for seq in 1..=20 {
        let accent = ACCENT_NAMES[usize::try_from(seq).unwrap() % ACCENT_NAMES.len()];
        let (_, change) = world.set(
            &world.founder,
            SpaceSetting::Accent,
            seq,
            Some(json!(accent)),
        );
        merge(&every, world.founder.key(), vec![change.clone()], &verify).unwrap();
        newest = Some(change);
    }
    merge(&last, world.founder.key(), vec![newest.unwrap()], &verify).unwrap();
    let members = members(&every, &verify).unwrap().unwrap();
    assert_eq!(members.records().len(), 2, "the root and the newest change");
    assert_eq!(members.next_seq(SpaceSetting::Accent.key()), Some(21));
    assert_eq!(digest(&every), digest(&last));
    // An older change sent again is not taken back.
    let (_, stale) = world.set(&world.founder, SpaceSetting::Accent, 3, Some(json!("rose")));
    let change = merge(&every, world.founder.key(), vec![stale], &verify).unwrap();
    assert!(!change.stored);
    assert_eq!(digest(&every), digest(&last));
    // A change is not history of who is in the Space.
    assert!(
        members
            .log()
            .iter()
            .all(|entry| entry.record_type != SpaceMemberType::Setting)
    );
}
const ACCENT_NAMES: [&str; 6] = crate::room::ACCENTS;

/// A desk removed keeps the values it set while its removal keeps what it
/// signed: nothing it signs afterwards, at any counter, sets a value or
/// takes the kept one out, whichever a desk heard first, the removal or the
/// later change. A desk removed as compromised takes its values with it,
/// and the Space falls back to the newest value a desk still in it set.
#[test]
fn a_removed_desks_settings_stand_while_kept_and_a_compromised_desks_fall_back() {
    let (world, root) = World::new(SPACE);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (_, first) = world.set(
        &world.founder,
        SpaceSetting::InboxKeepDays,
        1,
        Some(json!(90)),
    );
    let (mini_set_id, mini_set) =
        world.set(&mini, SpaceSetting::InboxKeepDays, 2, Some(json!(365)));
    let base = vec![root, mini_in, first, mini_set];
    assert_eq!(
        held(&world.evaluate(&base), SpaceSetting::InboxKeepDays),
        Some(Some(json!(365)))
    );
    let (_, kept) = world.remove(&world.founder, &mini, &[mini_set_id]);
    let mut removed = base;
    removed.push(kept);
    assert_eq!(
        held(&world.evaluate(&removed), SpaceSetting::InboxKeepDays),
        Some(Some(json!(365)))
    );
    for seq in [3, 9_000] {
        let (_, after) = world.set(&mini, SpaceSetting::InboxKeepDays, seq, Some(json!(1)));
        let (_, cleared) = world.set(&mini, SpaceSetting::InboxKeepDays, seq + 1, None);
        let mut later = removed.clone();
        later.extend([after, cleared]);
        let members = world.evaluate(&later);
        assert_eq!(
            held(&members, SpaceSetting::InboxKeepDays),
            Some(Some(json!(365))),
            "a removed desk neither sets a value nor takes out the kept one ({seq})"
        );
    }

    // On real desks, heard in either order, the same records and value: the
    // desk that heard the later change first lets the kept record go, and
    // takes it back with the remover's list, whose removal names it.
    let dir = tempfile::tempdir().unwrap();
    let space = spaces::ensure(&Log::open(dir.path().join("studio"))).unwrap();
    let (world, root) = World::new(&space.id);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (_, studio_set) = world.set(
        &world.founder,
        SpaceSetting::InboxKeepDays,
        1,
        Some(json!(90)),
    );
    let (mini_set_id, mini_set) =
        world.set(&mini, SpaceSetting::InboxKeepDays, 2, Some(json!(365)));
    let (_, kept) = world.remove(&world.founder, &mini, &[mini_set_id]);
    let (_, after) = world.set(&mini, SpaceSetting::InboxKeepDays, 3, Some(json!(1)));
    // What the remover sends: everything it holds, the kept record among it.
    let remover = vec![mini_in.clone(), studio_set.clone(), mini_set.clone(), kept];
    let mut digests = BTreeSet::new();
    for name in ["removal-first", "change-first", "one-batch"] {
        let log = desk_log(dir.path(), name, &space);
        found(&log, &root, &verify).unwrap();
        let me = world.founder.key();
        match name {
            "removal-first" => {
                merge(&log, me, remover.clone(), &verify).unwrap();
                merge(&log, me, vec![after.clone()], &verify).unwrap();
            }
            "change-first" => {
                for record in [&mini_in, &studio_set, &mini_set, &after] {
                    merge(&log, me, vec![record.clone()], &verify).unwrap();
                }
                let list = super::members(&log, &verify).unwrap().unwrap();
                assert_eq!(
                    held(&list, SpaceSetting::InboxKeepDays),
                    Some(Some(json!(1))),
                    "before the removal, mini's later change stands"
                );
                merge(&log, me, remover.clone(), &verify).unwrap();
            }
            _ => {
                let mut all = remover.clone();
                all.push(after.clone());
                merge(&log, me, all, &verify).unwrap();
            }
        }
        let members = super::members(&log, &verify).unwrap().unwrap();
        assert_eq!(
            held(&members, SpaceSetting::InboxKeepDays),
            Some(Some(json!(365))),
            "{name}"
        );
        digests.insert(digest(&log).unwrap());
    }
    assert_eq!(digests.len(), 1, "every order holds the same records");

    let (world, root) = World::new(SPACE);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (_, first) = world.set(
        &world.founder,
        SpaceSetting::PersonName,
        1,
        Some(json!("Sam")),
    );
    let (_, mini_set) = world.set(&mini, SpaceSetting::PersonName, 2, Some(json!("Al")));
    let base = vec![root, mini_in, first, mini_set];
    let (_, compromised) = world.remove(&world.founder, &mini, &[]);
    let mut gone = base;
    gone.push(compromised);
    assert_eq!(
        held(&world.evaluate(&gone), SpaceSetting::PersonName),
        Some(Some(json!("Sam")))
    );
}

/// A Space setting's record is its value as the setting's own check writes
/// it, and nothing else; the Space's name is never cleared; and a server
/// signs only the four settings that are a server's to change (A1).
#[test]
fn a_space_settings_record_holds_one_checked_value_and_its_signer_is_by_kind() {
    let (world, root) = World::new(SPACE);
    let (server, server_in) = world.admit(&world.founder, "srv", Server);
    let only =
        |record: SpaceMemberRecord| world.evaluate(&[root.clone(), server_in.clone(), record]);
    let refused = |members: Members| members.records().len() == 2;
    for (setting, value) in [
        (SpaceSetting::Accent, json!("purple")),
        (SpaceSetting::PersonName, json!(" Sam ")),
        (SpaceSetting::ChapterIdleHours, json!(337)),
        (SpaceSetting::InboxKeepDays, json!("off")),
        (SpaceSetting::Name, json!("Two  spaces")),
        (SpaceSetting::Name, json!("")),
    ] {
        let (_, record) = world.set(&world.founder, setting, 1, Some(value.clone()));
        assert!(refused(only(record)), "{setting:?} {value}");
    }
    let (_, unnamed) = world.set(&world.founder, SpaceSetting::Name, 1, None);
    assert!(refused(only(unnamed)), "the Space's name is never cleared");
    let (_, zero) = world.set(&world.founder, SpaceSetting::Accent, 0, Some(json!("teal")));
    assert!(refused(only(zero)), "a change counts from one");
    let mut extra = world
        .set(&world.founder, SpaceSetting::Accent, 1, Some(json!("teal")))
        .1;
    extra.ext.insert("on".into(), true.into());
    let (_, extra) = signed(extra, world.founder.subject.sign_key.as_deref().unwrap());
    assert!(refused(only(extra)), "nothing rides along");

    for (setting, value) in [
        (SpaceSetting::Name, json!("Home")),
        (SpaceSetting::PersonName, json!("Sam")),
        (SpaceSetting::Accent, json!("teal")),
        (SpaceSetting::ChapterIdleHours, json!(4)),
    ] {
        assert!(setting.server_signs());
        let (_, by_server) = world.set(&server, setting, 1, Some(value.clone()));
        let members = only(by_server);
        assert_eq!(held(&members, setting), Some(Some(value)), "{setting:?}");
    }
    // The three that are a desktop's: a server's record of one, its value
    // or its clearing, is no record at all.
    for setting in [
        SpaceSetting::InboxKeepDays,
        SpaceSetting::ArchiveAfterDays,
        SpaceSetting::QuietTurnsPerHour,
    ] {
        assert!(!setting.server_signs());
        let value = crate::room::normalize_setting(setting.key(), &json!(1)).unwrap();
        let (_, set) = world.set(&server, setting, 1, Some(value));
        assert!(refused(only(set)), "{setting:?}");
        let (_, cleared) = world.set(&server, setting, 1, None);
        assert!(refused(only(cleared)), "{setting:?} cleared");
    }
    // Nor does one win a fold against a desktop's, however high it counts.
    let (_, desktop) = world.set(
        &world.founder,
        SpaceSetting::QuietTurnsPerHour,
        1,
        Some(json!(20)),
    );
    let (_, server_high) = world.set(
        &server,
        SpaceSetting::QuietTurnsPerHour,
        9,
        Some(json!(1000)),
    );
    let members = world.evaluate(&[root.clone(), server_in.clone(), desktop, server_high]);
    assert_eq!(
        held(&members, SpaceSetting::QuietTurnsPerHour),
        Some(Some(json!(20)))
    );
    assert_eq!(members.records().len(), 3);
    // A server still signs no other setting.
    let off = world.comms(&server, 1, false);
    assert!(refused(only(off)));
}

/// A4, Shield item 4: a Space setting's counter is bounded by time, never
/// by what the desk it is handed to happens to hold, so catching up is
/// taking the newest record. A desk that was on for every change, one that
/// was off and hears only the compacted newest, one that joins late, and
/// one that hears the changes split or in one batch all take the same
/// winner and hold the same records. A counter past the time its record
/// says it was signed is no record, one ahead of this desk's clock waits
/// for a later sync, and no counter can pass the largest a reader holds.
#[test]
fn a_space_setting_counter_is_bounded_by_time_and_every_desk_catches_up() {
    let dir = tempfile::tempdir().unwrap();
    let space = spaces::ensure(&Log::open(dir.path().join("studio"))).unwrap();
    let (world, root) = World::new(&space.id);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (gone, gone_in) = world.admit(&world.founder, "gone", Desktop);
    let me = world.founder.key();
    let accent = |desk: &Desk, seq: u64, value: &str| {
        world
            .set(desk, SpaceSetting::Accent, seq, Some(json!(value)))
            .1
    };
    // Counters that leap: one desk counts one past what it holds, another
    // far past it, as a member trying to leave a value nobody outranks
    // would, but never past the time it signed at.
    let changes = vec![
        accent(&world.founder, 1, "teal"),
        accent(&mini, 2, "rose"),
        accent(&world.founder, 1_000_000, "iris"),
        accent(&mini, 1_000_000_000_000, "teal"),
        accent(&gone, 1_500_000_000_000, "rose"),
    ];
    let (_, removal) = world.remove(&world.founder, &gone, &[]);
    let admissions = vec![mini_in, gone_in];
    let mut digests = BTreeSet::new();
    let mut winners = BTreeSet::new();
    for name in ["on", "off", "late", "one-batch", "removal-first"] {
        let log = desk_log(dir.path(), name, &space);
        found(&log, &root, &verify).unwrap();
        match name {
            // On for every change, one sync each.
            "on" => {
                merge(&log, me, admissions.clone(), &verify).unwrap();
                for change in &changes {
                    merge(&log, me, vec![change.clone()], &verify).unwrap();
                }
                merge(&log, me, vec![removal.clone()], &verify).unwrap();
            }
            // Off from the first change: it hears only what an on desk
            // still holds, the compacted newest.
            "off" => {
                merge(&log, me, admissions.clone(), &verify).unwrap();
                merge(&log, me, vec![changes[0].clone()], &verify).unwrap();
                let on = desk_log(dir.path(), "on", &space);
                let held = super::members(&on, &verify).unwrap().unwrap();
                merge(&log, me, held.records(), &verify).unwrap();
            }
            // Joins after it all, from the same compacted list.
            "late" => {
                let on = desk_log(dir.path(), "on", &space);
                let held = super::members(&on, &verify).unwrap().unwrap();
                merge(&log, me, held.records(), &verify).unwrap();
            }
            "one-batch" => {
                let mut all = admissions.clone();
                all.extend(changes.iter().cloned());
                all.push(removal.clone());
                merge(&log, me, all, &verify).unwrap();
            }
            _ => {
                let mut first = admissions.clone();
                first.push(removal.clone());
                merge(&log, me, first, &verify).unwrap();
                for change in changes.iter().rev() {
                    merge(&log, me, vec![change.clone()], &verify).unwrap();
                }
            }
        }
        let members = super::members(&log, &verify).unwrap().unwrap();
        winners.insert(format!("{:?}", held(&members, SpaceSetting::Accent)));
        assert_eq!(
            held(&members, SpaceSetting::Accent),
            Some(Some(json!("teal"))),
            "{name}: mini's leap wins; the removed desk's sets nothing"
        );
        digests.insert(digest(&log).unwrap());
        // The next change counts past the winner and is in time.
        let next = members.next_seq(SpaceSetting::Accent.key()).unwrap();
        assert_eq!(next, 1_000_000_000_001, "{name}");
        assert!(space_seq_in_time(next, now()));
    }
    assert_eq!(winners.len(), 1);
    assert_eq!(digests.len(), 1, "every desk holds the same records");

    let log = desk_log(dir.path(), "clock", &space);
    found(&log, &root, &verify).unwrap();
    // A counter past its own signing time is no record on any desk.
    let mut early = world
        .set(&world.founder, SpaceSetting::Accent, 1, Some(json!("teal")))
        .1;
    early.seq = u64::try_from(SIGNED_AT).unwrap() + 1;
    let (_, early) = signed(early, world.founder.subject.sign_key.as_deref().unwrap());
    let change = merge(&log, me, vec![early], &verify).unwrap();
    assert!(!change.stored, "{change:?}");
    // One signed ahead of this desk's clock waits: refused now, and taken
    // by a later sync once the clock has reached it (not modelled here:
    // it is the same record, judged by the same rule).
    let ahead = now() + i64::try_from(SPACE_SETTING_AHEAD_MS).unwrap() + 60_000;
    let mut future = world
        .set(&world.founder, SpaceSetting::Accent, 1, Some(json!("rose")))
        .1;
    future.ts = ahead;
    future.seq = u64::try_from(ahead).unwrap();
    let (_, future) = signed(future, world.founder.subject.sign_key.as_deref().unwrap());
    let change = merge(&log, me, vec![future], &verify).unwrap();
    assert!(!change.stored && change.dropped == 1, "{change:?}");
    let within = now() + 1_000;
    let mut soon = world
        .set(&world.founder, SpaceSetting::Accent, 1, Some(json!("iris")))
        .1;
    soon.ts = within;
    soon.seq = u64::try_from(within).unwrap();
    let (_, soon) = signed(soon, world.founder.subject.sign_key.as_deref().unwrap());
    let change = merge(&log, me, vec![soon], &verify).unwrap();
    assert!(change.stored, "within the window is taken: {change:?}");
    // Past the largest counter a reader holds exactly is no record.
    let mut over = world
        .set(&world.founder, SpaceSetting::Accent, 1, Some(json!("teal")))
        .1;
    over.seq = SEQ_MAX + 1;
    over.ts = i64::MAX;
    let (_, over) = signed(over, world.founder.subject.sign_key.as_deref().unwrap());
    assert_eq!(world.evaluate(&[root, over]).records().len(), 1);
}

/// A4: the settings' room is the desks in the Space now, one record a
/// setting each. A full Space fills it, a desk's newer change replaces its
/// own, and a desk removed leaves room for the desk that takes its place,
/// though its own records stay.
#[test]
fn the_settings_room_counts_the_desks_in_the_space_now() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::open(dir.path().join("studio"));
    let space = spaces::ensure(&log).unwrap();
    let (world, root) = World::new(&space.id);
    found(&log, &root, &verify).unwrap();
    let me = world.founder.key();
    let mut desks = vec![world.founder.clone()];
    let mut admissions = Vec::new();
    for index in 1..DESKS_MAX {
        let (desk, record) = world.admit(&world.founder, &format!("desk-{index}"), Desktop);
        desks.push(desk);
        admissions.push(record);
    }
    merge(&log, me, admissions, &verify).unwrap();
    let value = |setting: SpaceSetting| match setting {
        SpaceSetting::Name => json!("Home"),
        SpaceSetting::PersonName => json!("Sam"),
        SpaceSetting::Accent => json!("teal"),
        _ => crate::room::normalize_setting(setting.key(), &json!(5)).unwrap(),
    };
    let every: Vec<_> = desks
        .iter()
        .flat_map(|desk| {
            SpaceSetting::ALL
                .into_iter()
                .map(|setting| world.set(desk, setting, 1, Some(value(setting))).1)
        })
        .collect();
    assert_eq!(every.len(), SPACE_SETTING_RECORDS_MAX);
    let change = merge(&log, me, every, &verify).unwrap();
    assert!(change.stored && !change.full, "{change:?}");
    let (_, one_more) = world.set(&desks[1], SpaceSetting::Accent, 2, Some(json!("rose")));
    let change = merge(&log, me, vec![one_more], &verify).unwrap();
    assert!(
        change.stored,
        "a desk's newer change replaces its own: {change:?}"
    );

    let (_, gone) = world.remove(&world.founder, &desks[2], &[]);
    let (late, late_in) = world.admit(&world.founder, "late", Desktop);
    merge(&log, me, vec![gone, late_in], &verify).unwrap();
    let (_, from_late) = world.set(&late, SpaceSetting::Accent, 3, Some(json!("iris")));
    let change = merge(&log, me, vec![from_late], &verify).unwrap();
    assert!(change.stored && !change.full, "{change:?}");
    let members = super::members(&log, &verify).unwrap().unwrap();
    assert_eq!(members.settings[&SpaceSetting::Accent], Some(json!("iris")));
}

/// Shield round 3, item 5: a change made for a seat of another device is
/// judged by the list it is committed into, read under the lock it is
/// written under, so a device the Space lets go after the seat's first
/// check and before the commit changes nothing; with the device still
/// held, the same change is taken.
#[test]
fn a_change_checked_at_commit_is_judged_by_the_list_it_is_committed_into() {
    let dir = tempfile::tempdir().unwrap();
    let space = spaces::ensure(&Log::open(dir.path().join("studio"))).unwrap();
    let (world, root) = World::new(&space.id);
    let me = world.founder.key();
    let (phone, phone_in) = world.admit(&world.founder, "phone", Phone);
    let phone_key = phone.subject.key.clone();
    let holds_phone = |members: &Members| {
        members
            .trusts(&phone_key)
            .map(|_| ())
            .ok_or_else(|| "The Space let that device go.".to_string())
    };
    let (_, change) = world.set(&world.founder, SpaceSetting::Accent, 1, Some(json!("teal")));

    let revoked = desk_log(dir.path(), "revoked", &space);
    found(&revoked, &root, &verify).unwrap();
    merge(&revoked, me, vec![phone_in.clone()], &verify).unwrap();
    // The seat was checked here, while the phone was held; then the phone
    // is let go, before the seat's change is committed.
    assert!(holds_phone(&super::members(&revoked, &verify).unwrap().unwrap()).is_ok());
    let (_, removal) = world.remove(&world.founder, &phone, &[]);
    merge(&revoked, me, vec![removal], &verify).unwrap();
    let refused = merge_if(&revoked, me, vec![change.clone()], &verify, &holds_phone);
    assert_eq!(refused.unwrap_err(), "The Space let that device go.");
    let members = super::members(&revoked, &verify).unwrap().unwrap();
    assert_eq!(
        held(&members, SpaceSetting::Accent),
        None,
        "nothing was signed in"
    );

    let held_log = desk_log(dir.path(), "held", &space);
    found(&held_log, &root, &verify).unwrap();
    merge(&held_log, me, vec![phone_in], &verify).unwrap();
    let taken = merge_if(&held_log, me, vec![change], &verify, &holds_phone).unwrap();
    assert!(taken.stored);
}

/// A removal keeps one change a setting of the desk it removes, however many
/// it names: a desk holds that one and the signer's newest, so a removal
/// cannot be used to fill the list. A change only some of the removals of a
/// desk keep holds nothing, whichever order a desk hears them in.
#[test]
fn what_removals_keep_of_a_desk_is_one_change_a_setting_in_every_order() {
    let dir = tempfile::tempdir().unwrap();
    let space = spaces::ensure(&Log::open(dir.path().join("studio"))).unwrap();
    let (world, root) = World::new(&space.id);
    let (mini, mini_in) = world.admit(&world.founder, "mini", Desktop);
    let (gone, gone_in) = world.admit(&world.founder, "gone", Desktop);
    let me = world.founder.key();
    let (ids, changes): (Vec<_>, Vec<_>) = (1..=20)
        .map(|seq| world.set(&gone, SpaceSetting::ArchiveAfterDays, seq, Some(json!(seq))))
        .unzip();
    // One removal names all but the newest, the other two of the older ones.
    let few = [ids[4].clone(), ids[6].clone()];
    let (_, by_studio) = world.remove(&world.founder, &gone, &ids[..19]);
    let (_, by_mini) = world.remove(&mini, &gone, &few);
    let of_gone = |members: &Members| {
        members
            .records()
            .iter()
            .filter(|record| record.record_type == SpaceMemberType::Setting)
            .count()
    };
    let orders: [Vec<SpaceMemberRecord>; 3] = [
        [changes.clone(), vec![by_studio.clone(), by_mini.clone()]].concat(),
        [
            vec![by_studio.clone()],
            changes.clone(),
            vec![by_mini.clone()],
        ]
        .concat(),
        [vec![by_mini, by_studio], changes].concat(),
    ];
    let logs: Vec<Log> = orders
        .into_iter()
        .enumerate()
        .map(|(at, order)| {
            let log = desk_log(dir.path(), &format!("desk-{at}"), &space);
            found(&log, &root, &verify).unwrap();
            merge(&log, me, vec![mini_in.clone(), gone_in.clone()], &verify).unwrap();
            for record in order {
                merge(&log, me, vec![record], &verify).unwrap();
                assert!(of_gone(&super::members(&log, &verify).unwrap().unwrap()) <= 2);
            }
            log
        })
        .collect();
    // Each desk sends the others what it holds, as their channels do.
    for _ in 0..2 {
        for from in &logs {
            let held = super::members(from, &verify).unwrap().unwrap().records();
            for to in &logs {
                merge(to, me, held.clone(), &verify).unwrap();
            }
        }
    }
    let digests: BTreeSet<_> = logs.iter().map(|log| digest(log).unwrap()).collect();
    assert_eq!(digests.len(), 1, "every desk holds the same records");
    for log in &logs {
        let members = super::members(log, &verify).unwrap().unwrap();
        assert_eq!(
            held(&members, SpaceSetting::ArchiveAfterDays),
            Some(Some(json!(7))),
            "the newest change both removals keep"
        );
    }
}

/// A list with no room for another setting refuses the new changes only: the
/// change a desk already had taken stays, rather than going with the one
/// that would have replaced it.
#[test]
fn a_full_settings_room_keeps_the_change_it_would_have_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::open(dir.path().join("studio"));
    let space = spaces::ensure(&log).unwrap();
    let (world, root) = World::new(&space.id);
    found(&log, &root, &verify).unwrap();
    let me = world.founder.key();
    let value = |setting: SpaceSetting, first: bool| match setting {
        SpaceSetting::Name => json!(if first { "Home" } else { "Away" }),
        SpaceSetting::PersonName => json!("Sam"),
        SpaceSetting::Accent => json!("teal"),
        _ => crate::room::normalize_setting(setting.key(), &json!(5)).unwrap(),
    };
    // More desks than a list admits at once, as two that filled up apart
    // can leave it holding.
    let mut batch = Vec::new();
    let mut desks = vec![world.founder.clone()];
    for index in 0..DESKS_MAX {
        let (desk, record) = world.admit(&world.founder, &format!("desk-{index}"), Desktop);
        desks.push(desk);
        batch.push(record);
    }
    for desk in &desks[..DESKS_MAX] {
        for setting in SpaceSetting::ALL {
            batch.push(world.set(desk, setting, 1, Some(value(setting, true))).1);
        }
    }
    assert!(!merge(&log, me, batch, &verify).unwrap().full);
    let newer = world
        .set(
            &world.founder,
            SpaceSetting::Name,
            2,
            Some(value(SpaceSetting::Name, false)),
        )
        .1;
    let one_more = world
        .set(
            &desks[DESKS_MAX],
            SpaceSetting::Accent,
            1,
            Some(json!("iris")),
        )
        .1;
    let change = merge(&log, me, vec![newer.clone(), one_more], &verify).unwrap();
    assert!(change.full, "{change:?}");
    let members = super::members(&log, &verify).unwrap().unwrap();
    let mine = |members: &Members| {
        members
            .records()
            .iter()
            .filter(|record| {
                record.subject.id == SpaceSetting::Name.key()
                    && record.signer == world.founder.subject.id
            })
            .map(|record| record.seq)
            .collect::<Vec<_>>()
    };
    assert_eq!(mine(&members), [1], "the held change stays");
    // Alone, the same change takes its own place.
    assert!(merge(&log, me, vec![newer], &verify).unwrap().stored);
    let members = super::members(&log, &verify).unwrap().unwrap();
    assert_eq!(mine(&members), [2]);
}
