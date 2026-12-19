//! Two desks, linked: what crosses and what does not.
//!
//! The channel between them is stood in for here by a pump that hands each
//! call to the other room's federation handler, the way `remote/link.rs`
//! does over the sealed channel. What is under test is the rooms' half: the
//! roster each publishes, and the inbox items that cross (`tests/inbox.rs`).

use super::*;
use crate::driver::{MessageKind, Update};
use crate::log::StreamId;
use crate::mcp::server::TeammateTools;
use crate::session::tests::{DeskKeys, Fake, Scripted, enrol, persona, scratch};
use crate::test_support::until;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::{Ed25519KeyPair, KeyPair};
use tokio::sync::mpsc;

const TEST_SPACE_ID: &str = "8b9bbde0-d246-40c7-8b68-83ed403a5ed8";
const TEST_SIGN_SEED: [u8; 32] = [7u8; 32];
const TEST_SELF_KEY_BYTES: [u8; 32] = [9u8; 32];

fn test_signer() -> (Ed25519KeyPair, String) {
    let pair = Ed25519KeyPair::from_seed_unchecked(&TEST_SIGN_SEED).unwrap();
    let sign_key = URL_SAFE_NO_PAD.encode(pair.public_key().as_ref());
    (pair, sign_key)
}

fn sign_member_record(
    record_type: crate::contract::SpaceMemberType,
    subject: crate::contract::SpaceMemberSubject,
    mut ext: serde_json::Map<String, Value>,
    ts: i64,
) -> crate::contract::SpaceMemberRecord {
    let (pair, sign_key) = test_signer();
    ext.insert("signerKey".into(), Value::String(sign_key));
    let mut nonce = [0u8; 16];
    nonce[..8].copy_from_slice(&ts.to_le_bytes());
    ext.insert("nonce".into(), Value::String(URL_SAFE_NO_PAD.encode(nonce)));
    let mut record = crate::contract::SpaceMemberRecord {
        v: 1,
        space: TEST_SPACE_ID.into(),
        record_type,
        subject,
        signer: "self-desk".into(),
        seq: 0,
        ts,
        ext,
        sig: String::new(),
    };
    let bytes = crate::members::signed_bytes(&record).expect("signed_bytes");
    record.sig = URL_SAFE_NO_PAD.encode(pair.sign(&bytes).as_ref());
    record
}

/// Ensures `room` has a valid Space root (with `"self-desk"` as founder) and
/// returns `(root_id, self_sign_key, self_noise_key)`.
fn ensure_test_space_root(room: &Room) -> (String, String, String) {
    let verify = &crate::remote::members::verify;
    let (_, sign_key) = test_signer();
    let self_key = URL_SAFE_NO_PAD.encode(TEST_SELF_KEY_BYTES);
    if let Ok(Some(members)) = crate::members::members(&room.log, verify) {
        return (members.root().to_string(), sign_key, self_key);
    }
    let root_record = sign_member_record(
        crate::contract::SpaceMemberType::Desk,
        crate::contract::SpaceMemberSubject {
            id: "self-desk".into(),
            key: self_key.clone(),
            sign_key: Some(sign_key.clone()),
            name: Some("Self".into()),
            reach: None,
            kind: Some(crate::contract::SpaceMemberKind::Desktop),
        },
        serde_json::Map::new(),
        1_700_000_000_000,
    );
    let members = crate::members::found(&room.log, &root_record, verify).unwrap();
    (members.root().to_string(), sign_key, self_key)
}

/// Sets Space-wide `comms` via a real signed `SpaceSnapshot` and applies the
/// switch side effects on `room`.
async fn set_space_comms(room: &Arc<Room>, on: bool) {
    let verify = &crate::remote::members::verify;
    {
        let _door = room.linked_door.lock().await;
        let (root, sign_key, _) = ensure_test_space_root(room);
        let (pair, _) = test_signer();
        let members = crate::members::members(&room.log, verify).unwrap().unwrap();
        let current = crate::members::load_snapshot(&room.log, verify).unwrap();
        let mut snapshot = match current {
            Some(mut snap) => {
                snap.epoch += 1;
                snap.comms_seq += 1;
                snap.comms = on;
                snap.signer = "self-desk".into();
                snap.signer_key = sign_key;
                snap.sig.clear();
                snap
            }
            None => crate::contract::SpaceSnapshot {
                v: crate::members::SNAPSHOT_VERSION,
                space: TEST_SPACE_ID.into(),
                root,
                epoch: 1,
                members: crate::members::snapshot_members(&members),
                relay: None,
                relay_seq: 0,
                comms_seq: 1,
                comms: on,
                signer: "self-desk".into(),
                signer_key: sign_key,
                sig: String::new(),
            },
        };
        let bytes =
            crate::members::snapshot_signed_bytes(&snapshot).expect("snapshot_signed_bytes");
        snapshot.sig = URL_SAFE_NO_PAD.encode(pair.sign(&bytes).as_ref());
        crate::members::store_snapshot(&room.log, &snapshot, verify).unwrap();
    }
    room.apply_space_comms(on).await;
}

/// Admits `peer_id` (with base64url Noise `peer_key`) into `room`'s Space list
/// so `in_same_space` returns `true` for that link.
fn admit_in_space(room: &Room, peer_id: &str, peer_key: &str) {
    let verify = &crate::remote::members::verify;
    let (root, _, self_key) = ensure_test_space_root(room);
    let mut ext = serde_json::Map::new();
    ext.insert("root".into(), Value::String(root.clone()));
    ext.insert("signerAdmission".into(), Value::String(root));
    let record = sign_member_record(
        crate::contract::SpaceMemberType::Desk,
        crate::contract::SpaceMemberSubject {
            id: peer_id.into(),
            key: peer_key.into(),
            sign_key: Some(URL_SAFE_NO_PAD.encode([5u8; 32])),
            name: Some(peer_id.into()),
            reach: None,
            kind: Some(crate::contract::SpaceMemberKind::Desktop),
        },
        ext,
        1_700_000_000_001,
    );
    crate::members::merge(&room.log, &self_key, vec![record], verify).unwrap();
}

const LAPTOP: &str = "laptop-desk";
const GRIZZLY: &str = "grizzly-desk";

fn answers() -> Scripted {
    Scripted::turns(
        (0..20)
            .map(|i| {
                vec![
                    Update::Message {
                        kind: MessageKind::Agent,
                        id: format!("lou-{i}"),
                        text: format!("runner {i} is green"),
                    },
                    Update::Turn {
                        stop_reason: "end_turn".into(),
                        usage: None,
                    },
                ]
            })
            .collect(),
    )
}

/// The pumps stand in for a channel that proved both keys and one Space.
fn save_link(log: &crate::log::Log, desk_id: &str, name: &str, dials: bool) {
    let space = crate::spaces::Space {
        id: "8b9bbde0-d246-40c7-8b68-83ed403a5ed8".into(),
        name: "Studio".into(),
    };
    crate::spaces::join(log, &space).unwrap();
    let key = format!("{desk_id}-key");
    linked::save(
        log,
        &Record {
            desk_id: desk_id.into(),
            name: name.into(),
            dials,
            key: Some(key.clone()),
            space: Some(linked::SpaceBinding::Bound { id: space.id, key }),
            teammates: Vec::new(),
            called: None,
            whole: false,
            unconfirmed: None,
            admission: None,
            found: false,
            found_claim: None,
            endpoints: None,
        },
    )
    .unwrap();
}

/// A desk with one teammate, linked with the other desk by record.
fn desk(name: &str, teammate: (&str, &str), other: (&str, &str), dials: bool) -> Arc<Room> {
    desk_with(name, teammate, other, dials, Fake::new(answers()))
}

/// [`desk`], its agents being `agents`.
fn desk_with(
    name: &str,
    teammate: (&str, &str),
    other: (&str, &str),
    dials: bool,
    agents: Arc<Fake>,
) -> Arc<Room> {
    let log = scratch(name);
    let mut one = persona(teammate.0);
    one.name = teammate.1.to_string();
    enrol(&log, &one);
    save_link(&log, other.0, other.1, dials);
    Room::with_agents(log, Arc::new(DeskKeys), agents)
}

/// The laptop with Clementine and grizzly with Lou, linked both ways.
fn pair(name: &str) -> (Arc<Room>, Arc<Room>) {
    (
        desk(
            &format!("{name}-laptop"),
            ("clementine", "Clementine"),
            (GRIZZLY, "grizzly"),
            true,
        ),
        desk(
            &format!("{name}-grizzly"),
            ("lou", "Lou"),
            (LAPTOP, "laptop"),
            false,
        ),
    )
}

/// One direction of an open channel: `from`'s roster published to `to`, as
/// the channel does before anything else, then every call `from` makes for
/// `to_id`'s desk answered by `to`'s federation handler, as from `from_id`.
fn pump(
    from: &Arc<Room>,
    to: &Arc<Room>,
    from_id: &str,
    to_id: &str,
) -> (u64, tokio::task::JoinHandle<()>) {
    pump_saying(from, to, from_id, to_id, linked::FEATURES)
}

/// [`pump`], with `from`'s roster saying it takes `features`: none for a
/// desk older than them.
fn pump_saying(
    from: &Arc<Room>,
    to: &Arc<Room>,
    from_id: &str,
    to_id: &str,
    features: &[&str],
) -> (u64, tokio::task::JoinHandle<()>) {
    pump_recorded(from, to, from_id, to_id, features, Crossed::default())
}

/// What crossed one direction of a channel, frame by frame, as words:
/// `roster <teammates> <side>`, `deliver <kind>`, `unlink`.
type Crossed = Arc<std::sync::Mutex<Vec<String>>>;

/// [`pump_saying`], each frame `from` sent written down in `crossed`.
fn pump_recorded(
    from: &Arc<Room>,
    to: &Arc<Room>,
    from_id: &str,
    to_id: &str,
    features: &[&str],
    crossed: Crossed,
) -> (u64, tokio::task::JoinHandle<()>) {
    let features: Vec<String> = features.iter().map(ToString::to_string).collect();
    // What `from` publishes to `to_id`'s desk: its teammates and its side of
    // the switch, said only by a desk that speaks it.
    let speaks = features.iter().any(|said| said == linked::COMMS);
    let hello = move |from: &Room, to_id: &str| {
        (
            from.federation_roster_entries(to_id),
            from.link_side(to_id).filter(|_| speaks),
        )
    };
    let mut published = hello(from, to_id);
    let said = |crossed: &Crossed,
                now: &(Vec<LinkedTeammate>, Option<crate::contract::LinkSide>)| {
        crossed
            .lock()
            .unwrap()
            .push(format!("roster {} {:?}", now.0.len(), now.1));
    };
    said(&crossed, &published);
    to.federation_roster(from_id, published.0.clone(), features.clone(), published.1)
        .unwrap();
    let (calls, mut waiting) = mpsc::channel::<linked::Call>(32);
    let generation = from.links.opened(to_id, calls);
    let nudge = from.links.nudger(to_id);
    let to = to.clone();
    let sender = Arc::downgrade(from);
    let from_id = from_id.to_string();
    let to_id = to_id.to_string();
    let task = tokio::spawn(async move {
        loop {
            // As the real channel does (`remote/link.rs`): the roster goes
            // again ahead of a call when it has changed, and at once when
            // this side's switch moved.
            let call = tokio::select! {
                call = waiting.recv() => call,
                () = nudge.notified() => None,
            };
            if let Some(now) = sender
                .upgrade()
                .map(|from| hello(&from, &to_id))
                .filter(|now| *now != published)
            {
                said(&crossed, &now);
                let _ = to.federation_roster(&from_id, now.0.clone(), features.clone(), now.1);
                published = now;
            }
            let Some(call) = call else {
                if waiting.is_closed() && waiting.is_empty() {
                    return;
                }
                continue;
            };
            let kind = call.params["delivery"]["kind"].as_str().unwrap_or_default();
            crossed.lock().unwrap().push(match call.cmd {
                "federation.deliver" => format!("deliver {kind}"),
                other => other.trim_start_matches("federation.").to_string(),
            });
            let answer = match call.cmd {
                "federation.deliver" => {
                    // What the real handler does: a frame it cannot read is
                    // refused before anything runs.
                    match serde_json::from_value(call.params["delivery"].clone()) {
                        Ok(delivery) => to.federation_deliver(&from_id, delivery).await,
                        Err(error) => Err(error.to_string()),
                    }
                }
                "federation.unlink" => to.unlinked(&from_id).await.map(|()| Value::Null),
                other => panic!("nothing sends {other} here"),
            };
            let _ = call.answer.send(answer.map_err(linked::CallError::Refused));
        }
    });
    (generation, task)
}

/// The channel between the two, open: each side's roster published to the
/// other, and calls answered both ways for as long as the test runs.
struct Channel {
    ends: [(u64, tokio::task::JoinHandle<()>); 2],
}

impl Channel {
    fn open(laptop: &Arc<Room>, grizzly: &Arc<Room>) -> Self {
        Self {
            ends: [
                pump(laptop, grizzly, LAPTOP, GRIZZLY),
                pump(grizzly, laptop, GRIZZLY, LAPTOP),
            ],
        }
    }

    /// The channel closes on both desks, as when one of them goes to sleep.
    fn close(self, laptop: &Arc<Room>, grizzly: &Arc<Room>) {
        let [(at_laptop, one), (at_grizzly, other)] = self.ends;
        laptop.links.closed(GRIZZLY, Some(at_laptop), None);
        grizzly.links.closed(LAPTOP, Some(at_grizzly), None);
        one.abort();
        other.abort();
    }
}

async fn send(room: &Arc<Room>, from: &str, to: &str) -> Result<String, String> {
    TeammateTools::new(room, from)
        .call(
            "send",
            &json!({"to": [to], "title": "CI runners", "message": "Check the CI runners."}),
        )
        .await
}

async fn list(room: &Arc<Room>, persona_id: &str) -> Vec<Value> {
    let listed = TeammateTools::new(room, persona_id)
        .call("list_teammates", &json!({}))
        .await
        .unwrap();
    serde_json::from_str::<Value>(&listed).unwrap()["teammates"]
        .as_array()
        .unwrap()
        .clone()
}

/// Only inbox items cross: a linked desk's request or aside, which would
/// wait on a card here with no item to hold it, is refused at this desk's
/// door, leaving nothing anywhere.
#[tokio::test]
async fn a_linked_desks_request_or_aside_is_refused_at_the_door_and_nothing_waits() {
    let (_laptop, grizzly) = pair("inbox-only");

    let request = LinkedDelivery::Request {
        request_id: "r1".into(),
        from_persona_id: "clementine".into(),
        to: "lou".into(),
        message: "Check the CI runners.".into(),
        intent: "ask".into(),
        continues: None,
        about: None,
        files: Vec::new(),
    };
    assert_eq!(
        grizzly
            .federation_deliver(LAPTOP, request)
            .await
            .unwrap_err(),
        INBOX_ONLY
    );
    let aside = LinkedDelivery::Aside {
        id: "a1".into(),
        from_persona_id: "clementine".into(),
        to: "lou".into(),
        from: crate::contract::ThreadId::dm("clementine"),
        text: "psst".into(),
        level: crate::contract::AsideLevel::Nudge,
        about: None,
        request_id: None,
        files: Vec::new(),
    };
    assert_eq!(
        grizzly.federation_deliver(LAPTOP, aside).await.unwrap_err(),
        INBOX_ONLY
    );
    assert!(
        grizzly
            .log
            .load(&StreamId::Room)
            .iter()
            .all(|event| event["kind"] != "exchange_pair"),
        "nothing was queued"
    );
    assert_eq!(
        crate::store::asides::of(&grizzly.log, "lou"),
        [] as [crate::contract::Aside; 0]
    );
    assert_eq!(grizzly.tape("lou"), [] as [Value; 0]);
    assert_eq!(
        crate::store::inbox::of(&grizzly.log, "lou"),
        [] as [crate::contract::InboxItem; 0]
    );
}

#[tokio::test]
async fn a_name_two_teammates_share_is_refused_with_every_choice() {
    let (laptop, grizzly) = pair("ambiguous");
    let mut local_lou = persona("lou-here");
    local_lou.name = "Lou".into();
    enrol(&laptop.log, &local_lou);
    let _channel = Channel::open(&laptop, &grizzly);

    let refused = send(&laptop, "clementine", "lou").await.unwrap_err();
    assert_eq!(
        refused,
        format!(
            "2 teammates are called 'lou': Lou on this desk (personaId lou-here); Lou on grizzly \
             (personaId {GRIZZLY}/lou). Name the one you mean by its personaId, or as Name on Desk \
             for one on a linked desk."
        )
    );
    // Each is named plainly, and each is reached: the one here in its
    // inbox, the linked one by its desk.
    send(&laptop, "clementine", "lou-here").await.unwrap();
    send(&laptop, "clementine", "Lou on grizzly").await.unwrap();
    assert_eq!(crate::store::inbox::of(&laptop.log, "lou-here").len(), 1);
    until("Lou on grizzly has it", || {
        crate::store::inbox::of(&grizzly.log, "lou").len() == 1
    })
    .await;
}

/// A linked desk is sent Lou's roster row and profile — his goal, agent,
/// model and capabilities, a granted server by its name — and lists them
/// as a local colleague's; never his workspace, the server's address or
/// login, his grants' ids or his allowed senders.
#[tokio::test]
async fn a_linked_desk_is_sent_roster_rows_and_nothing_else() {
    let (laptop, grizzly) = pair("roster-fields");
    grizzly
        .log
        .append(
            &StreamId::Room,
            &json!({"kind": "setting", "id": "mcpServers", "value": [
                {"id": "docs-server-id", "name": "Docs", "type": "http",
                 "url": "https://mcp.example/sk-live-URLTOKEN",
                 "auth": {"mode": "header", "name": "X-Leaky-Header"}},
            ]}),
        )
        .unwrap();
    let mut lou = grizzly.persona("lou").unwrap();
    lou.cwd = "/Users/lou/sk-live-CWDTOKEN".into();
    lou.model_id = Some("openai/gpt-5".into());
    lou.mcp_policy = crate::contract::McpPolicy {
        mode: crate::contract::PolicyMode::All,
        server_ids: Vec::new(),
    };
    crate::room::append_persona(&grizzly.log, &lou).unwrap();
    let published = serde_json::to_value(grizzly.federation_roster_entries(LAPTOP)).unwrap();
    for row in published.as_array().unwrap() {
        let mut fields: Vec<&str> = row
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        fields.sort_unstable();
        assert_eq!(
            fields,
            [
                "activity",
                "agent",
                "capabilities",
                "effort",
                "goal",
                "model",
                "name",
                "personaId",
                "state",
                "workingOn"
            ]
        );
        let mut working_on: Vec<&str> = row["workingOn"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        working_on.sort_unstable();
        assert_eq!(working_on, ["lastTurnAt", "title"]);
    }
    let sent = published.to_string();
    for never in [
        "sk-live",
        "mcp.example",
        "X-Leaky-Header",
        "docs-server-id",
        "someone-allowed",
        &*std::env::temp_dir().to_string_lossy(),
    ] {
        assert!(!sent.contains(never), "{never} crossed the link: {sent}");
    }

    let _channel = Channel::open(&laptop, &grizzly);
    let listed = list(&laptop, "clementine").await;
    assert_eq!(listed[0]["desk"], "grizzly");
    assert_eq!(listed[0]["goal"], lou.goal);
    assert_eq!(listed[0]["agent"], "Hotline Agent");
    assert_eq!(listed[0]["model"], "openai/gpt-5");
    assert_eq!(listed[0]["capabilities"]["computer"], "none");
    assert_eq!(listed[0]["capabilities"]["mcpServers"], json!(["Docs"]));
    assert_eq!(listed[0]["capabilities"]["reach"], "whole machine");
}

#[test]
fn an_answer_is_cut_to_fit_one_of_the_links_frames_however_it_escapes() {
    let fits = |reply: &str| {
        let frame = json!({"id": 1, "cmd": "federation.deliver", "params": {"delivery":
            LinkedDelivery::Result { request_id: "r".into(), reply: crossing(reply), failed: false, stopped_by_person: false }}});
        frame.to_string().len() < 1024 * 1024
    };
    assert_eq!(crossing("runner 3 is green"), "runner 3 is green");
    assert_eq!(crossing(&"x".repeat(300_000)).len(), REPLY_MAX);
    for worst in ["\"", "\u{1}", "\u{1F980}"] {
        assert!(fits(&worst.repeat(REPLY_MAX)), "{worst:?}");
    }
}

/// The roster a linked desk is sent every few seconds is made again each
/// time a working teammate's tape grows, and reads that tape whole at most
/// once for it, however long it is: the open chapter's title comes from the
/// tape's activity and the last turn's time from the tail the row reads.
/// What the other desk is shown is unchanged: the open chapter's title, the
/// goal once it closes, and when the teammate last said anything.
#[tokio::test]
async fn the_roster_of_a_working_teammate_reads_its_growing_tape_whole_at_most_once() {
    let log = scratch("roster-growing-tape").with_fold_budget(0);
    let mut lou = persona("lou");
    lou.goal = "Keep the runners green".into();
    enrol(&log, &lou);
    // Linked with grizzly: a desk with no link record is published nobody.
    save_link(&log, GRIZZLY, "grizzly", true);
    let room = Room::with_agents(log, Arc::new(DeskKeys), Fake::new(answers()));
    let stream = StreamId::Tape("lou".into());
    let working_on = |room: &Room| {
        room.federation_roster_entries(GRIZZLY)
            .into_iter()
            .find(|row| row.persona_id == "lou")
            .unwrap()
            .working_on
    };
    let at = |ts: i64| {
        chrono::DateTime::from_timestamp_millis(ts)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    let marker = json!({"kind": "chapter", "id": "c1", "ts": 1_000, "backendId": "hotline",
                        "title": "Runner triage"});
    room.log.append(&stream, &marker).unwrap();
    let first = working_on(&room);
    assert_eq!(first.title, "Runner triage");
    assert_eq!(first.last_turn_at, None);

    room.log.take_parse_counts();
    for i in 0..5 {
        let ts = 2_000 + i * 1_000;
        let kind = if i % 2 == 0 { "user" } else { "agent" };
        room.log
            .append(
                &stream,
                &json!({"kind": kind, "id": format!("m{i}"), "ts": ts, "text": "runner"}),
            )
            .unwrap();
        room.log
            .append(
                &stream,
                &json!({"kind": "tool", "id": format!("t{i}"), "ts": ts + 1,
                                     "status": "in_progress", "title": "Run tests"}),
            )
            .unwrap();
        let now = working_on(&room);
        assert_eq!(now.title, "Runner triage");
        assert_eq!(now.last_turn_at, Some(at(ts)));
    }
    let mut closed = marker;
    closed["endedAt"] = json!(9_000);
    room.log.append(&stream, &closed).unwrap();
    let after = working_on(&room);
    assert_eq!(
        after.title, "Keep the runners green",
        "a closed chapter is not current"
    );
    assert_eq!(after.last_turn_at, Some(at(6_000)));
    let parsed = room.log.take_parse_counts().remove(&stream).unwrap_or(0);
    assert_eq!(
        parsed, 0,
        "the growing tape was parsed whole {parsed} times"
    );
}

mod comms;
mod files;
mod inbox;

/// Security review L4: a channel that outlives its link for a moment (an
/// unlink between the record's check and the channel's token) is shown
/// nobody, though comms were on.
#[tokio::test]
async fn a_desk_with_no_link_record_is_published_nobody() {
    let (laptop, grizzly) = pair("roster-unlinked");
    assert_ne!(grizzly.federation_roster_entries(LAPTOP), Vec::new());
    assert_ne!(laptop.federation_roster_entries(GRIZZLY), Vec::new());
    linked::remove(&grizzly.log, LAPTOP).unwrap();
    assert_eq!(grizzly.federation_roster_entries(LAPTOP), Vec::new());
    // Nor any desk it never linked with.
    assert_eq!(laptop.federation_roster_entries("never-linked"), Vec::new());
}

/// task-613: a desk linked with two others, a corner of a ring. A roster
/// that names another desk's teammate (a `deskId/personaId`) or this desk's
/// own is cut to the sender's own; each teammate is listed once, keyed by
/// its desk; what this desk publishes to either is its own teammates alone;
/// a hand-off addressed past this desk is refused at its door, never passed
/// on; and the same hand-off sent twice is kept once.
#[tokio::test]
async fn a_desk_linked_with_two_lists_each_teammate_once_and_passes_nothing_between_them() {
    use crate::contract::LinkedDelivery;
    let hub = desk("ring-corner", ("ada", "Ada"), ("bee-desk", "bee"), false);
    save_link(&hub.log, "cee-desk", "cee", true);
    let row = |id: &str, name: &str| LinkedTeammate {
        persona_id: id.into(),
        name: name.into(),
        state: "idle".into(),
        ..Default::default()
    };
    let features: Vec<String> = linked::FEATURES.iter().map(ToString::to_string).collect();
    hub.federation_roster(
        "bee-desk",
        vec![
            row("bob", "Bob"),
            row("cee-desk/cleo", "Cleo"),
            row("ring-corner/ada", "Ada"),
        ],
        features.clone(),
        None,
    )
    .unwrap();
    hub.federation_roster("cee-desk", vec![row("cleo", "Cleo")], features, None)
        .unwrap();
    let listed = list(&hub, "ada").await;
    let mut ids: Vec<&str> = listed
        .iter()
        .map(|row| row["personaId"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["bee-desk/bob", "cee-desk/cleo"]);
    for other in ["bee-desk", "cee-desk"] {
        let published: Vec<String> = hub
            .federation_roster_entries(other)
            .into_iter()
            .map(|row| row.persona_id)
            .collect();
        assert_eq!(published, ["ada"], "to {other}");
    }

    let item = |to: &str| -> LinkedDelivery {
        serde_json::from_value(json!({"kind": "item", "id": "bee-item-1",
            "fromPersonaId": "bob", "to": to, "title": "Hand off", "body": "Take it.",
            "wants": "work"}))
        .unwrap()
    };
    let refused = hub
        .federation_deliver("bee-desk", item("cee-desk/cleo"))
        .await
        .unwrap();
    assert_eq!(refused["delivery"], "refused", "{refused}");
    assert!(
        crate::paths::linked_inboxes(hub.log.root()).is_empty(),
        "nothing is kept here for another desk"
    );
    for _ in 0..2 {
        let landed = hub
            .federation_deliver("bee-desk", item("ada"))
            .await
            .unwrap();
        assert_ne!(landed["delivery"], "refused", "{landed}");
    }
    let kept = crate::store::inbox::of(&hub.log, "ada")
        .into_iter()
        .filter(|item| item.title == "Hand off")
        .count();
    assert_eq!(kept, 1);
}

#[tokio::test]
async fn corrupt_space_snapshot_causes_space_comms_on_to_fail_closed() {
    let room = desk("corrupt-snap", ("ada", "Ada"), ("bob", "Bob"), true);
    let (_, _, _) = ensure_test_space_root(&room);
    assert!(room.space_comms_on());
    room.log
        .append(
            &StreamId::Room,
            &json!({
                "id": format!("{}:{TEST_SPACE_ID}", crate::members::SNAPSHOT_KIND),
                "kind": crate::members::SNAPSHOT_KIND,
                "snapshot": {"broken": true},
                "ts": 1,
            }),
        )
        .unwrap();
    assert!(!room.space_comms_on());
}
