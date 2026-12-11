//! Files with an inbox item across a link (`inbox/fetch.rs`): named by the
//! item, kept on the sending desk, and fetched by the receiving desk a
//! piece at a time only once its person lets the item in; checked there
//! against what the item said, by that desk's own count, and received
//! under names made plain there.

use super::*;
use crate::contract::{InboxItem, InboxOutcome, InboxState, LinkedFetch};
use crate::session::inbox::fetch::{CHUNK_BYTES, landing_name};
use crate::session::peers::COLLAB_REQUEST_PREFIX;
use crate::store::inbox as kept;
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

const LOU_THERE: &str = "grizzly-desk/lou";
const CLEM_THERE: &str = "laptop-desk/clementine";

type Lie = Box<dyn Fn(&LinkedFetch) -> Result<Value, String> + Send>;

/// What grizzly asked the laptop for, piece by piece; a gate each ask waits
/// at when one is set; and a laptop that answers as it is told to instead
/// of as it should, when one is set.
#[derive(Default)]
struct Fetches {
    asked: Mutex<Vec<LinkedFetch>>,
    gate: Mutex<Option<Arc<tokio::sync::Semaphore>>>,
    lie: Mutex<Option<Lie>>,
    /// The longest answer frame, in bytes, as the link would carry it.
    longest: Mutex<usize>,
}

impl Fetches {
    fn asked(&self) -> Vec<LinkedFetch> {
        self.asked.lock().unwrap().clone()
    }

    fn gate(&self, permits: usize) -> Arc<tokio::sync::Semaphore> {
        let gate = Arc::new(tokio::sync::Semaphore::new(permits));
        *self.gate.lock().unwrap() = Some(gate.clone());
        gate
    }

    fn lie(&self, lie: impl Fn(&LinkedFetch) -> Result<Value, String> + Send + 'static) {
        *self.lie.lock().unwrap() = Some(Box::new(lie));
    }
}

/// Grizzly's half of the channel, watched: as [`pump`], each fetch it asks
/// of the laptop recorded, held at the gate and answered as `fetches` says.
fn pump_watching(
    grizzly: &Arc<Room>,
    laptop: &Arc<Room>,
    fetches: Arc<Fetches>,
) -> (u64, tokio::task::JoinHandle<()>) {
    laptop
        .federation_roster(
            GRIZZLY,
            grizzly.federation_roster_entries(LAPTOP),
            linked::FEATURES.iter().map(ToString::to_string).collect(),
            Some(crate::contract::LinkSide::On),
        )
        .unwrap();
    let (calls, mut waiting) = mpsc::channel::<linked::Call>(32);
    let generation = grizzly.links.opened(LAPTOP, calls);
    let laptop = laptop.clone();
    let task = tokio::spawn(async move {
        while let Some(call) = waiting.recv().await {
            let delivery =
                serde_json::from_value::<LinkedDelivery>(call.params["delivery"].clone());
            let answer = match delivery {
                Ok(LinkedDelivery::Fetch(fetch)) => {
                    fetches.asked.lock().unwrap().push(fetch.clone());
                    let gate = fetches.gate.lock().unwrap().clone();
                    if let Some(gate) = gate {
                        gate.acquire().await.unwrap().forget();
                    }
                    let lied = fetches.lie.lock().unwrap().as_ref().map(|lie| lie(&fetch));
                    let answer = match lied {
                        Some(lied) => lied,
                        None => {
                            laptop
                                .federation_deliver(GRIZZLY, LinkedDelivery::Fetch(fetch))
                                .await
                        }
                    };
                    if let Ok(answer) = &answer {
                        let frame = json!({"id": 1, "ok": true, "result": answer}).to_string();
                        let mut longest = fetches.longest.lock().unwrap();
                        *longest = (*longest).max(frame.len());
                    }
                    answer
                }
                Ok(delivery) => laptop.federation_deliver(GRIZZLY, delivery).await,
                Err(error) => Err(error.to_string()),
            };
            let _ = call.answer.send(answer.map_err(linked::CallError::Refused));
        }
    });
    (generation, task)
}

/// The channel open both ways, grizzly's fetches watched.
fn open_watching(laptop: &Arc<Room>, grizzly: &Arc<Room>, fetches: &Arc<Fetches>) -> Channel {
    Channel {
        ends: [
            pump(laptop, grizzly, LAPTOP, GRIZZLY),
            pump_watching(grizzly, laptop, fetches.clone()),
        ],
    }
}

/// A file in the senders' working directory, by its name there.
fn a_file(tag: &str, bytes: &[u8]) -> String {
    let name = format!("{tag}-{}.bin", std::process::id());
    std::fs::write(std::env::temp_dir().join(&name), bytes).unwrap();
    name
}

/// 1.2 MB that no two pieces of repeat: three pieces across a link.
fn big() -> Vec<u8> {
    (0..1_200_000u32)
        .map(|at| (at % 251) as u8 ^ (at / 251) as u8)
        .collect()
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Every file in a teammate's received folder, by its path there.
fn received(room: &Room, persona: &str) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(dir: &Path, under: &Path, found: &mut Vec<(PathBuf, Vec<u8>)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, under, found);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                found.push((path.strip_prefix(under).unwrap().to_path_buf(), bytes));
            }
        }
    }
    let dir = crate::session::files_between::received_dir(room.log.root(), persona);
    let mut found = Vec::new();
    walk(&dir, &dir, &mut found);
    found.sort();
    found
}

/// What the desk holds under an item's key: the sender's files, or the
/// pieces fetched for one.
fn held_under(room: &Room, id: &str) -> Option<Vec<String>> {
    let dir = room
        .log
        .root()
        .join("files-between")
        .join(format!("inbox-{id}"));
    let entries = std::fs::read_dir(dir).ok()?;
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Some(names)
}

fn lous(grizzly: &Room) -> Vec<InboxItem> {
    kept::of(&grizzly.log, "lou")
}

fn sent_there(laptop: &Room) -> Vec<InboxItem> {
    kept::of(&laptop.log, LOU_THERE)
}

fn cards(room: &Room, persona: &str) -> Vec<Value> {
    room.tape(persona)
        .into_iter()
        .filter(|event| {
            event["kind"] == "permission"
                && event["requestId"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(COLLAB_REQUEST_PREFIX))
                && event.get("decision").is_none_or(Value::is_null)
        })
        .collect()
}

async fn answer_card(room: &Arc<Room>, persona: &str, answer: &str) {
    until("the card", || cards(room, persona).len() == 1).await;
    let request = cards(room, persona)[0]["requestId"]
        .as_str()
        .unwrap()
        .to_string();
    room.answer_permission(persona, &request, answer)
        .await
        .unwrap();
}

async fn send_files(laptop: &Arc<Room>, title: &str, files: &[String]) -> Value {
    let said = TeammateTools::new(laptop, "clementine")
        .call(
            "send",
            &json!({"to": ["Lou on grizzly"], "title": title,
                    "message": format!("the words of {title}"), "files": files}),
        )
        .await
        .unwrap();
    serde_json::from_str(&said).unwrap()
}

/// An item as the laptop's desk would deliver it, naming `files`.
fn wire_with(id: &str, files: Value) -> Value {
    json!({"kind": "item", "id": id, "fromPersonaId": "clementine", "to": "lou",
           "title": "Figures", "body": "the figures", "wants": "answer", "files": files})
}

async fn deliver(room: &Arc<Room>, frame: Value) -> Result<Value, String> {
    let delivery: LinkedDelivery =
        serde_json::from_value(frame).map_err(|error| error.to_string())?;
    room.federation_deliver(LAPTOP, delivery).await
}

/// The bytes asked for, as an honest desk holding `bytes` gives them.
fn piece_of(bytes: &[u8], fetch: &LinkedFetch) -> Value {
    use base64::Engine;
    let at = usize::try_from(fetch.at).unwrap();
    let piece = &bytes[at..at + fetch.len as usize];
    json!({"data": base64::engine::general_purpose::STANDARD.encode(piece)})
}

fn only_item(grizzly: &Room) -> InboxItem {
    let items = lous(grizzly);
    assert_eq!(items.len(), 1, "{items:?}");
    items.into_iter().next().unwrap()
}

// ---------------------------------------------------------------------------
// Done when: a teammate's files reach a linked teammate's workspace
// ---------------------------------------------------------------------------

/// Clementine sends Lou on grizzly two files, one of three pieces. Lou's
/// Always lets it in at once: grizzly fetches each piece, no piece's frame
/// past the link's 1 MiB, and only once both are whole is the item in
/// Lou's inbox, saying where they are, each byte for byte in Lou's received
/// folder. The laptop then lets its copies go.
#[tokio::test]
async fn files_sent_to_a_linked_teammate_land_in_its_received_folder_once_let_in() {
    let (laptop, grizzly) = pair("files-land");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let notes = b"runner 3 flakes on Tuesdays".to_vec();
    let logs = big();
    let files = [
        a_file("land-notes", &notes),
        a_file("land-logs", &logs),
        a_file("land-empty", b""),
    ];

    let said = send_files(&laptop, "Runner logs", &files).await;
    assert!(
        [
            "Lou: let in on grizzly, its files on their way",
            "Lou: in inbox"
        ]
        .contains(&said["delivery"].as_str().unwrap()),
        "{said}"
    );
    let sent = sent_there(&laptop).remove(0);
    assert_eq!(sent.files, files);
    assert_eq!(sent.far_files[1].size, logs.len() as u64);
    assert_eq!(sent.far_files[1].sha256, sha(&logs));

    until("Lou has it", || {
        lous(&grizzly).iter().any(|item| !item.held)
    })
    .await;
    let item = only_item(&grizzly);
    assert_eq!(item.state, InboxState::New);
    assert!(!item.fetching);
    assert!(
        item.body
            .starts_with("the words of Runner logs\n\nFiles from Clementine on laptop"),
        "{}",
        item.body
    );
    let folder = Path::new("clementine@laptop-desk");
    assert_eq!(
        received(&grizzly, "lou"),
        [
            (folder.join(&files[2]), Vec::new()),
            (folder.join(&files[1]), logs.clone()),
            (folder.join(&files[0]), notes),
        ]
    );
    let asked = fetches.asked();
    assert_eq!(
        asked.len(),
        4,
        "one piece of one file, three of the other, none of the empty one"
    );
    assert!(asked.iter().all(|fetch| fetch.len <= CHUNK_BYTES));
    let longest = *fetches.longest.lock().unwrap();
    assert!(longest < 1024 * 1024, "a piece's frame is {longest} bytes");
    assert_eq!(held_under(&grizzly, &item.id), None, "no piece is left");
    until("the laptop is told it is in", || {
        sent_there(&laptop)[0].crossing == Some(crate::contract::InboxCrossing::In)
    })
    .await;
    until("the laptop lets its copies go", || {
        held_under(&laptop, &sent.id).is_none()
    })
    .await;
}

// ---------------------------------------------------------------------------
// No byte before the item is let in
// ---------------------------------------------------------------------------

/// C2. The person is shown what an item would bring before letting it in:
/// the card says how many files it carries and what they come to, and the
/// held item keeps the total for its row.
#[tokio::test]
async fn the_card_says_how_many_files_an_item_carries_and_what_they_come_to() {
    let (laptop, grizzly) = pair("files-card-words");
    let _channel = Channel::open(&laptop, &grizzly);
    let files = [a_file("card-notes", b"abc"), a_file("card-logs", &big())];
    send_files(&laptop, "Logs", &files).await;
    until("the card", || cards(&grizzly, "lou").len() == 1).await;
    let card = cards(&grizzly, "lou").remove(0);
    let title = card["title"].as_str().unwrap();
    assert!(
        title.ends_with(" The item carries 2 files, 1.1 MB."),
        "{title}"
    );
    let held = only_item(&grizzly);
    assert_eq!(held.files_bytes, 1_200_003);
    assert_eq!(held.files.len(), 2);
}

/// An item with files held for the card on grizzly asks nothing of the
/// laptop, which keeps the files; the person's yes starts the fetch, and
/// the item is unseen by Lou until its files have come.
#[tokio::test]
async fn no_byte_of_a_file_is_fetched_before_its_item_is_let_in() {
    let (laptop, grizzly) = pair("files-before");
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let files = [a_file("before", b"quarterly figures")];
    let said = send_files(&laptop, "Figures", &files).await;
    assert_eq!(
        said["delivery"], "Lou: held on grizzly, waiting on the person's card",
        "{said}"
    );
    until("the card", || cards(&grizzly, "lou").len() == 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let held = only_item(&grizzly);
    assert!(held.held && !held.fetching);
    assert_eq!(held.files, files, "named, by this desk's plain names");
    assert_eq!(fetches.asked(), [], "nothing asked while it is held");
    assert_eq!(held_under(&grizzly, &held.id), None);
    assert_eq!(received(&grizzly, "lou"), []);
    let sent = sent_there(&laptop).remove(0);
    assert_eq!(held_under(&laptop, &sent.id), Some(files.to_vec()));

    answer_card(&grizzly, "lou", "allow").await;
    until("Lou has it", || !only_item(&grizzly).held).await;
    assert_eq!(fetches.asked().len(), 1);
    assert_eq!(received(&grizzly, "lou").len(), 1);
}

/// A held item the person declines, or that expires held, fetches nothing
/// ever, and the laptop lets its files go once told.
#[tokio::test]
async fn a_held_item_declined_or_expired_never_fetches_and_the_sender_lets_its_files_go() {
    for ending in ["deny", "expire"] {
        let (laptop, grizzly) = pair(&format!("files-never-{ending}"));
        let fetches = Arc::new(Fetches::default());
        let _channel = open_watching(&laptop, &grizzly, &fetches);
        let files = [a_file(&format!("never-{ending}"), b"figures")];
        send_files(&laptop, "Figures", &files).await;
        let sent = sent_there(&laptop).remove(0);
        if ending == "deny" {
            answer_card(&grizzly, "lou", "deny").await;
        } else {
            until("the card", || cards(&grizzly, "lou").len() == 1).await;
            let later = crate::session::now_ms() + crate::session::inbox::expire_after() + 1_000;
            grizzly.inbox_due(later).await;
        }
        until("it closes on grizzly", || {
            only_item(&grizzly).state == InboxState::Closed
        })
        .await;
        let item = only_item(&grizzly);
        until("the laptop's copy closes", || {
            sent_there(&laptop)[0].state == InboxState::Closed
        })
        .await;
        until("the laptop lets its files go", || {
            held_under(&laptop, &sent.id).is_none()
        })
        .await;
        grizzly.forward_to(LAPTOP);
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(fetches.asked(), [], "{ending}: nothing was ever asked");
        assert_eq!(received(&grizzly, "lou"), [], "{ending}");
        assert_eq!(held_under(&grizzly, &item.id), None, "{ending}");
    }
}

// ---------------------------------------------------------------------------
// The receiver's caps, by its own count
// ---------------------------------------------------------------------------

/// What an item may say of its files is held to this desk's caps at the
/// door: more than ten files, more than 25 MB together, or a hash that is
/// not one refuses the item whole, and nothing is kept.
#[tokio::test]
async fn an_item_naming_more_files_or_bytes_than_the_caps_is_refused_whole() {
    let (laptop, grizzly) = pair("files-caps-door");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let _channel = Channel::open(&laptop, &grizzly);
    let one = |name: &str, size: u64| json!({"name": name, "size": size, "sha256": sha(b"x")});
    let eleven: Vec<Value> = (0..11).map(|at| one(&format!("f{at}"), 1)).collect();
    let mb = 1024 * 1024;
    let cases = [
        ("eleven", json!(eleven)),
        (
            "over 25 MB",
            json!([one("a", 20 * mb), one("b", 5 * mb + 1)]),
        ),
        ("one huge", json!([one("a", u64::MAX)])),
        (
            "overflowing",
            json!([one("a", u64::MAX), one("b", u64::MAX)]),
        ),
        (
            "no hash",
            json!([{"name": "a", "size": 1, "sha256": "not-a-hash"}]),
        ),
        (
            "upper hash",
            json!([{"name": "a", "size": 1, "sha256": sha(b"x").to_uppercase()}]),
        ),
    ];
    for (at, (case, files)) in cases.into_iter().enumerate() {
        let answer = deliver(&grizzly, wire_with(&format!("cap-{at}"), files))
            .await
            .unwrap();
        assert_eq!(
            (answer["delivery"].as_str(), answer["why"].as_str()),
            (Some("refused"), Some("invalid")),
            "{case}"
        );
    }
    // Bytes, or a field a file does not have, refuse the frame.
    let carried = wire_with("data", json!([{"name": "a", "data": "YQ=="}]));
    assert!(deliver(&grizzly, carried).await.is_err());
    assert_eq!(lous(&grizzly), []);
    // Ten files of 25 MB together are what one desk allows.
    let ten: Vec<Value> = (0..10)
        .map(|at| one(&format!("f{at}"), if at == 0 { 25 * mb - 9 } else { 1 }))
        .collect();
    let answer = deliver(&grizzly, wire_with("ten", json!(ten)))
        .await
        .unwrap();
    assert_eq!(answer["delivery"], "fetching", "{answer}");
}

/// A sending desk that answers a piece with more bytes than asked, or
/// fewer, ends the fetch: the item closes as dropped with why, what was
/// fetched is removed, nothing lands, and Lou never sees it.
#[tokio::test]
async fn a_piece_longer_or_shorter_than_asked_ends_the_fetch_and_removes_what_came() {
    for (case, skew) in [("more", 1i64), ("fewer", -1)] {
        let (laptop, grizzly) = pair(&format!("files-piece-{case}"));
        grizzly.allow_sender("lou", CLEM_THERE).unwrap();
        let fetches = Arc::new(Fetches::default());
        let _channel = open_watching(&laptop, &grizzly, &fetches);
        let bytes = big();
        fetches.lie(move |fetch| {
            use base64::Engine;
            // The first piece honest, the second off by one.
            let at = usize::try_from(fetch.at).unwrap();
            let len = if fetch.at == 0 {
                fetch.len as usize
            } else {
                usize::try_from(i64::from(fetch.len) + skew).unwrap()
            };
            let end = (at + len).min(bytes.len() + 1);
            let mut piece = bytes[at..end.min(bytes.len())].to_vec();
            piece.resize(len, 0);
            Ok(json!({"data": base64::engine::general_purpose::STANDARD.encode(piece)}))
        });
        let files = json!([{"name": "logs.bin", "size": 1_200_000, "sha256": sha(&big())}]);
        let answer = deliver(&grizzly, wire_with(case, files)).await.unwrap();
        assert_eq!(answer["delivery"], "fetching");
        until("the fetch ends", || {
            only_item(&grizzly).state == InboxState::Closed
        })
        .await;
        let item = only_item(&grizzly);
        assert_eq!(item.outcome, Some(InboxOutcome::Dropped), "{case}");
        assert_eq!(
            item.reason.as_deref(),
            Some(
                "Its files could not be fetched from laptop: the other desk sent a piece of another length than asked."
            ),
            "{case}"
        );
        assert_eq!(
            fetches.asked().len(),
            2,
            "{case}: it stopped at the bad piece"
        );
        assert_eq!(held_under(&grizzly, &item.id), None, "{case}");
        assert_eq!(received(&grizzly, "lou"), [], "{case}");
        assert_eq!(crate::store::inbox::received(&grizzly.log, "lou"), []);
    }
}

// ---------------------------------------------------------------------------
// Wrong hash, wrong size
// ---------------------------------------------------------------------------

/// Every piece comes as asked, but the file is not the one the item named:
/// another file of the same length, or the sender's own file changed after
/// it said its size. Refused once whole, everything fetched is removed and
/// nothing lands; the laptop is told it was dropped while its files were
/// being fetched.
#[tokio::test]
async fn a_file_of_the_wrong_hash_or_size_is_refused_and_what_was_fetched_is_removed() {
    // Another file of the same length, from a desk that lies.
    let (laptop, grizzly) = pair("files-wrong-hash");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let other: Vec<u8> = big().into_iter().map(|byte| byte ^ 1).collect();
    fetches.lie(move |fetch| Ok(piece_of(&other, fetch)));
    let files = json!([{"name": "logs.bin", "size": 1_200_000, "sha256": sha(&big())}]);
    deliver(&grizzly, wire_with("hash", files)).await.unwrap();
    until("the fetch ends", || {
        only_item(&grizzly).state == InboxState::Closed
    })
    .await;
    let item = only_item(&grizzly);
    assert_eq!(
        item.reason.as_deref(),
        Some(
            "Its files could not be fetched from laptop: a file was not what the item said it was."
        )
    );
    assert_eq!(fetches.asked().len(), 3, "all of it came before the check");
    assert_eq!(held_under(&grizzly, &item.id), None);
    assert_eq!(received(&grizzly, "lou"), []);

    // The laptop's own file shorter than it said: it cannot give the last
    // piece, and grizzly drops it, removing the pieces it had.
    let (laptop, grizzly) = pair("files-wrong-size");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    let files = [a_file("wrong-size", &big())];
    send_files(&laptop, "Logs", &files).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let sent = sent_there(&laptop).remove(0);
    let kept_there = laptop
        .log
        .root()
        .join("files-between")
        .join(format!("inbox-{}", sent.id))
        .join(&files[0]);
    std::fs::write(&kept_there, &big()[..700_000]).unwrap();
    let fetching = only_item(&grizzly);
    assert_eq!(held_under(&grizzly, &fetching.id), Some(vec!["0".into()]));
    gate.add_permits(10);
    until("the fetch ends", || {
        only_item(&grizzly).state == InboxState::Closed
    })
    .await;
    let item = only_item(&grizzly);
    assert_eq!(
        item.reason.as_deref(),
        Some("Its files could not be fetched from laptop: the other desk no longer gives them.")
    );
    assert_eq!(
        held_under(&grizzly, &item.id),
        None,
        "the piece fetched is removed"
    );
    assert_eq!(received(&grizzly, "lou"), []);
    until("the laptop is told", || {
        sent_there(&laptop)[0].state == InboxState::Closed
    })
    .await;
    assert_eq!(
        sent_there(&laptop)[0].reason.as_deref(),
        Some(
            "It was dropped on grizzly while its files were being fetched from here, before Lou saw it."
        )
    );
    until("the laptop lets its files go", || {
        held_under(&laptop, &sent.id).is_none()
    })
    .await;
}

// ---------------------------------------------------------------------------
// Sleeping and restarting desks
// ---------------------------------------------------------------------------

/// Grizzly has one piece of three when its channel closes and it restarts:
/// the item is still let in and fetching, raises no card, and once the
/// channel is back the fetch goes on from the second piece, not the first.
#[tokio::test]
async fn a_fetch_goes_on_from_where_it_was_after_the_receiving_desk_restarts() {
    let (laptop, grizzly) = pair("files-restart");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let channel = open_watching(&laptop, &grizzly, &fetches);
    fetches.gate(1);
    let logs = big();
    let files = [a_file("restart", &logs)];
    send_files(&laptop, "Logs", &files).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;
    assert_eq!(held_under(&grizzly, &id), Some(vec!["0".into()]));
    channel.close(&laptop, &grizzly);

    grizzly.stop_for_restart(std::time::Duration::ZERO).await;
    let log = grizzly.log.clone();
    drop(grizzly);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let grizzly = Room::with_agents(log, Arc::new(DeskKeys), Fake::new(answers()));
    let item = only_item(&grizzly);
    assert!(item.held && item.fetching && item.state != InboxState::Closed);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(
        cards(&grizzly, "lou").len(),
        0,
        "a let-in item raises no card"
    );

    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    until("Lou has it", || !only_item(&grizzly).held).await;
    let asked = fetches.asked();
    assert_eq!(
        asked[0].at,
        u64::from(CHUNK_BYTES),
        "it went on from the second piece"
    );
    assert_eq!(asked.len(), 2);
    assert_eq!(
        received(&grizzly, "lou"),
        [(Path::new("clementine@laptop-desk").join(&files[0]), logs)]
    );
}

/// Messages from the laptop turned off mid-fetch: what was fetched is let
/// go of, a piece that comes after is not written, and the item stays let
/// in; on again, the fetch starts over and lands. Unlinked mid-fetch: the
/// item closes, what was fetched is removed and nothing ever lands.
#[tokio::test]
async fn pausing_or_unlinking_mid_fetch_lets_go_of_what_was_fetched() {
    let (laptop, grizzly) = pair("files-pause");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    let logs = big();
    let files = [a_file("pause", &logs)];
    send_files(&laptop, "Logs", &files).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;
    assert_eq!(held_under(&grizzly, &id), Some(vec!["0".into()]));

    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
    assert_eq!(
        held_under(&grizzly, &id),
        None,
        "what was fetched is let go of"
    );
    gate.add_permits(1);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        held_under(&grizzly, &id),
        None,
        "the piece in flight is not written"
    );
    assert_eq!(fetches.asked().len(), 2, "nothing more is asked while off");
    let item = only_item(&grizzly);
    assert!(item.fetching && item.held && item.state != InboxState::Closed);
    assert_eq!(received(&grizzly, "lou"), []);

    gate.add_permits(10);
    grizzly.take_messages(LAPTOP, true, false).await.unwrap();
    until("Lou has it", || !only_item(&grizzly).held).await;
    assert_eq!(fetches.asked()[2].at, 0, "on again, it starts over");
    assert_eq!(
        received(&grizzly, "lou"),
        [(Path::new("clementine@laptop-desk").join(&files[0]), logs)]
    );

    let (laptop, grizzly) = pair("files-unlink");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    send_files(&laptop, "Logs", &[a_file("unlink", &big())]).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;
    grizzly.unlinked(LAPTOP).await.unwrap();
    gate.add_permits(10);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let item = only_item(&grizzly);
    assert_eq!(item.state, InboxState::Closed);
    assert_eq!(item.outcome, Some(InboxOutcome::Dropped));
    assert_eq!(held_under(&grizzly, &id), None);
    assert_eq!(received(&grizzly, "lou"), []);
}

/// The desk serving the files turns its side of "Allow cross-desk
/// communications" off mid-fetch: the piece in flight is refused there as
/// off, which pauses the fetch rather than failing it; what was fetched is
/// kept, nothing more is asked while that side is off, and on again the
/// fetch goes on from where it was and lands the item.
#[tokio::test]
async fn the_serving_side_turned_off_mid_fetch_pauses_it_and_on_again_it_goes_on() {
    let (laptop, grizzly) = pair("files-serving-off");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    let logs = big();
    let files = [a_file("serving-off", &logs)];
    send_files(&laptop, "Logs", &files).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;

    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    until("grizzly heard the laptop is off", || {
        grizzly.links.theirs(LAPTOP) == Some(crate::contract::LinkSide::Off)
    })
    .await;
    gate.add_permits(10);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    grizzly.forward_to(LAPTOP);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(fetches.asked().len(), 2, "nothing more is asked while off");
    let item = only_item(&grizzly);
    assert!(item.fetching && item.held && item.state != InboxState::Closed);
    assert_eq!(
        held_under(&grizzly, &id),
        Some(vec!["0".into()]),
        "what was fetched is kept"
    );

    laptop.take_messages(GRIZZLY, true, true).await.unwrap();
    until("Lou has it", || !only_item(&grizzly).held).await;
    assert_eq!(
        fetches.asked()[2].at,
        u64::from(CHUNK_BYTES),
        "it goes on from where it was"
    );
    assert_eq!(
        received(&grizzly, "lou"),
        [(Path::new("clementine@laptop-desk").join(&files[0]), logs)]
    );
}

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

/// Whatever a linked desk calls a file, this desk keeps it under one plain
/// name of its own, inside the sender's folder in the receiver's received
/// folder: never a path, never above it, never hidden, never long.
#[tokio::test]
async fn a_file_name_from_the_sender_never_becomes_a_path() {
    for (at, name) in [
        "../../escape.txt",
        "..",
        ".",
        "",
        "/etc/passwd",
        "C:\\Windows\\win.ini",
        "a/../../b",
        "..\\..\\x",
        "line\nbreak\r.txt",
        "nul\u{0}byte",
        ".bashrc",
        "   ",
        "a:stream",
        "CON",
        "nul.txt",
        "Com1.log",
        &"é".repeat(300),
    ]
    .iter()
    .enumerate()
    {
        let plain = landing_name(name, at);
        let mut parts = Path::new(&plain).components();
        assert!(
            matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none(),
            "{name:?} became {plain:?}"
        );
        assert!(
            !plain.contains(['/', '\\', ':', '\0']),
            "{name:?}: {plain:?}"
        );
        assert!(!plain.starts_with('.'), "{name:?}: {plain:?}");
        assert!(!plain.chars().any(char::is_control), "{name:?}: {plain:?}");
        assert!(plain.len() <= 200, "{name:?}: {} bytes", plain.len());
    }
    assert_eq!(landing_name("q3 figures.csv", 0), "q3 figures.csv");
    assert_eq!(landing_name("..", 2), "file-3");
    assert_eq!(landing_name("nul.txt", 0), "_nul.txt");
    assert_eq!(landing_name("console.txt", 0), "console.txt");

    let (laptop, grizzly) = pair("files-names");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    fetches.lie(|fetch| Ok(piece_of(b"escaped", fetch)));
    let files = json!([
        {"name": "../../../escape.txt", "size": 7, "sha256": sha(b"escaped")},
        {"name": "/tmp/escape.txt", "size": 7, "sha256": sha(b"escaped")},
    ]);
    deliver(&grizzly, wire_with("names", files)).await.unwrap();
    until("Lou has it", || !only_item(&grizzly).held).await;
    let folder = Path::new("clementine@laptop-desk");
    assert_eq!(
        received(&grizzly, "lou"),
        [
            (folder.join("_.._.._escape.txt"), b"escaped".to_vec()),
            (folder.join("_tmp_escape.txt"), b"escaped".to_vec()),
        ]
    );
    let root = grizzly.log.root();
    for above in [
        root.join("escape.txt"),
        root.join("received").join("escape.txt"),
        root.join("received").join("lou").join("escape.txt"),
    ] {
        assert!(!above.exists(), "{}", above.display());
    }
    // A name it already holds is never written over.
    fetches.lie(|fetch| Ok(piece_of(b"second!", fetch)));
    let again = json!([{"name": "../../../escape.txt", "size": 7, "sha256": sha(b"second!")}]);
    deliver(&grizzly, wire_with("names-again", again))
        .await
        .unwrap();
    until("Lou has the second", || {
        lous(&grizzly).iter().filter(|item| !item.held).count() == 2
    })
    .await;
    assert_eq!(
        received(&grizzly, "lou")[0],
        (folder.join("_.._.._escape (2).txt"), b"second!".to_vec())
    );
}

// ---------------------------------------------------------------------------
// The sending desk's half
// ---------------------------------------------------------------------------

/// The laptop gives a piece only to the desk it sent the item to, only of a
/// file the item named and inside it, no longer than a piece; the same ask
/// again is answered the same and changes nothing; once the item is closed
/// it gives none, and its files are gone.
#[tokio::test]
async fn a_piece_is_given_only_to_the_desk_the_item_went_to_while_it_is_open() {
    let (laptop, grizzly) = pair("files-serve");
    let _channel = Channel::open(&laptop, &grizzly);
    let logs = big();
    let files = [a_file("serve", &logs)];
    send_files(&laptop, "Logs", &files).await;
    let sent = sent_there(&laptop).remove(0);
    let ask = |id: &str, file: u32, at: u64, len: u32| LinkedFetch {
        id: id.into(),
        file,
        at,
        len,
    };
    let first = laptop
        .serve_chunk(GRIZZLY, &ask(&sent.id, 0, 0, CHUNK_BYTES))
        .unwrap();
    assert_eq!(first, piece_of(&logs, &ask(&sent.id, 0, 0, CHUNK_BYTES)));
    let again = laptop
        .serve_chunk(GRIZZLY, &ask(&sent.id, 0, 0, CHUNK_BYTES))
        .unwrap();
    assert_eq!(again, first, "asked again, answered the same");
    let last = ask(&sent.id, 0, 1_200_000 - 10, 10);
    assert_eq!(
        laptop.serve_chunk(GRIZZLY, &last).unwrap(),
        piece_of(&logs, &last)
    );
    for (case, desk, fetch) in [
        ("another desk", "mallory-desk", ask(&sent.id, 0, 0, 10)),
        ("no such item", GRIZZLY, ask("never-sent", 0, 0, 10)),
        ("no such file", GRIZZLY, ask(&sent.id, 1, 0, 10)),
        ("past its end", GRIZZLY, ask(&sent.id, 0, 1_200_000 - 9, 10)),
        ("from past its end", GRIZZLY, ask(&sent.id, 0, u64::MAX, 10)),
        (
            "longer than a piece",
            GRIZZLY,
            ask(&sent.id, 0, 0, CHUNK_BYTES + 1),
        ),
        ("nothing", GRIZZLY, ask(&sent.id, 0, 0, 0)),
    ] {
        assert!(laptop.serve_chunk(desk, &fetch).is_err(), "{case}");
    }
    assert_eq!(
        sent_there(&laptop),
        std::slice::from_ref(&sent),
        "asking changed nothing"
    );

    answer_card(&grizzly, "lou", "deny").await;
    until("the laptop's copy closes", || {
        sent_there(&laptop)[0].state == InboxState::Closed
    })
    .await;
    assert!(
        laptop
            .serve_chunk(GRIZZLY, &ask(&sent.id, 0, 0, 10))
            .is_err()
    );
    assert_eq!(held_under(&laptop, &sent.id), None);
}

/// Shield's fourth pass, U1: the name a piece is read under is the sending
/// desk's own record's, and a record (a restored one, say) whose file name
/// is a path outside the folder files are held in gives no piece of it.
#[tokio::test]
async fn no_piece_is_given_of_a_file_named_by_a_path() {
    let (laptop, grizzly) = pair("files-serve-path");
    let _channel = Channel::open(&laptop, &grizzly);
    let logs = big();
    send_files(&laptop, "Logs", &[a_file("serve-path", &logs)]).await;
    let sent = sent_there(&laptop).remove(0);
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("id_ed25519");
    std::fs::write(&secret, &logs).unwrap();
    let depth = "../".repeat(40);
    for name in [
        secret.display().to_string(),
        format!(
            "{depth}{}",
            secret.display().to_string().trim_start_matches('/')
        ),
        "a/b".to_string(),
        "..".to_string(),
    ] {
        let mut changed = sent.clone();
        changed.files = vec![name.clone()];
        laptop
            .log
            .append(&StreamId::Inbox(LOU_THERE.into()), &kept::line(&changed))
            .unwrap();
        let ask = LinkedFetch {
            id: sent.id.clone(),
            file: 0,
            at: 0,
            len: 10,
        };
        assert!(laptop.serve_chunk(GRIZZLY, &ask).is_err(), "{name}");
    }
}

// ---------------------------------------------------------------------------
// Answers and results carry files by the same rules
// ---------------------------------------------------------------------------

/// Lou answers Clementine's question with a file. An answer with a file
/// does not ride the question's grant, at home or across a link: it waits
/// on the laptop for the person's card, nothing fetched; their yes fetches
/// it from grizzly into Clementine's received folder.
#[tokio::test]
async fn an_answer_with_files_meets_the_card_and_is_fetched_once_let_in() {
    let (laptop, grizzly) = pair("files-answer");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let _channel = Channel::open(&laptop, &grizzly);
    let said = TeammateTools::new(&laptop, "clementine")
        .call(
            "send",
            &json!({"to": ["Lou on grizzly"], "title": "Which runner?", "message": "Which runner flakes?"}),
        )
        .await
        .unwrap();
    assert!(said.contains("in inbox"), "{said}");
    let asked = only_item(&grizzly);
    let report = a_file("answer", b"runner 3, on Tuesdays");
    TeammateTools::new(&grizzly, "lou")
        .call(
            "send",
            &json!({"to": [CLEM_THERE], "message": "Runner 3: the report says why.",
                    "reply_to": asked.id, "files": [report]}),
        )
        .await
        .unwrap();
    let theirs = |laptop: &Room| {
        kept::of(&laptop.log, "clementine")
            .into_iter()
            .find(|item| item.from == LOU_THERE)
    };
    until("held on the laptop", || {
        theirs(&laptop).is_some_and(|item| item.held)
    })
    .await;
    assert!(!theirs(&laptop).unwrap().fetching);
    assert_eq!(received(&laptop, "clementine"), []);

    assert_ne!(
        sent_there(&laptop)[0].state,
        InboxState::Closed,
        "the question waits with its answer"
    );
    answer_card(&laptop, "clementine", "allow").await;
    until("Clementine has it", || {
        theirs(&laptop).is_some_and(|item| !item.held)
    })
    .await;
    assert_eq!(
        sent_there(&laptop)[0].outcome,
        Some(InboxOutcome::Answered),
        "answered once its answer landed"
    );
    assert_eq!(
        received(&laptop, "clementine"),
        [(
            Path::new("lou@grizzly-desk").join(&report),
            b"runner 3, on Tuesdays".to_vec()
        )]
    );
    assert!(
        theirs(&laptop)
            .unwrap()
            .body
            .contains("Files from Lou on grizzly"),
    );
}
// ---------------------------------------------------------------------------
// Shield's probes, stage 2 (files across a link), head b2854799. Appended to
// crates/hotline-core/src/session/links/tests/files.rs. Each asserts the
// behaviour found, so a pass is the finding standing.
// ---------------------------------------------------------------------------

/// S1 (Shield), B1. The person's Stop of the pair, mid-fetch: a fetching
/// item has no card for the Stop to settle, so the Stop closes it itself,
/// as dropped in the person's words, lets go of what was fetched, and the
/// piece in flight is never written; nothing lands, and the laptop is told.
#[tokio::test]
async fn the_persons_stop_of_the_pair_mid_fetch_drops_the_item_and_lands_nothing() {
    let (laptop, grizzly) = pair("shield-s1");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    let files = [a_file("shield-s1", &big())];
    send_files(&laptop, "Logs", &files).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;

    grizzly.stop_exchange(CLEM_THERE, "lou").unwrap();
    let key = crate::paths::thread_key(CLEM_THERE, "lou").unwrap();
    assert!(grizzly.brake(&key).is_some(), "the pair is stopped");
    let item = only_item(&grizzly);
    assert_eq!(item.state, InboxState::Closed);
    assert_eq!(item.outcome, Some(InboxOutcome::Dropped));
    assert_eq!(
        item.reason.as_deref(),
        Some("The person stopped this exchange.")
    );
    assert_eq!(
        held_under(&grizzly, &id),
        None,
        "what was fetched is let go of"
    );

    gate.add_permits(10);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        held_under(&grizzly, &id),
        None,
        "the piece in flight is not written"
    );
    assert_eq!(received(&grizzly, "lou"), []);
    assert_eq!(crate::store::inbox::received(&grizzly.log, "lou"), []);
    until("the laptop is told", || {
        sent_there(&laptop)[0].state == InboxState::Closed
    })
    .await;
    assert_eq!(sent_there(&laptop)[0].outcome, Some(InboxOutcome::Dropped));
}

/// B1. At the pair's brake a fetch asks for nothing more: paused at the
/// cap, it waits with what it has, and goes on once the person says to
/// keep going.
#[tokio::test]
async fn a_fetch_asks_nothing_while_the_pair_is_paused_at_its_brake_and_goes_on_after() {
    let (laptop, grizzly) = pair("files-brake-paused");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    let logs = big();
    let files = [a_file("brake-paused", &logs)];
    send_files(&laptop, "Logs", &files).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;
    let key = crate::paths::thread_key(CLEM_THERE, "lou").unwrap();
    for _ in 0..crate::session::exchanges::EXCHANGE_CAP {
        grizzly.count_wake(&key, CLEM_THERE, "lou");
    }
    assert!(grizzly.brake(&key).is_some(), "paused at the cap");
    gate.add_permits(10);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        fetches.asked().len(),
        2,
        "nothing more is asked at the brake"
    );
    assert_eq!(
        held_under(&grizzly, &id),
        Some(vec!["0".into()]),
        "and nothing is lost"
    );
    assert!(only_item(&grizzly).fetching);

    grizzly.resume_exchange(CLEM_THERE, "lou").unwrap();
    grizzly.forward_to(LAPTOP);
    until("Lou has it", || !only_item(&grizzly).held).await;
    assert_eq!(
        received(&grizzly, "lou"),
        [(Path::new("clementine@laptop-desk").join(&files[0]), logs)]
    );
}

/// S2 (Shield), B2. The person's Revoke of the Always that let an item in,
/// mid-fetch: the item goes back to held for the card, as the next one
/// from that sender is, what was fetched is let go of and the piece in
/// flight is not written; nothing lands until the person allows it on the
/// card, and then it is fetched again from the start.
#[tokio::test]
async fn a_revoked_always_mid_fetch_sends_the_item_it_let_in_back_to_the_card() {
    let (laptop, grizzly) = pair("shield-s2");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    let logs = big();
    let files = [a_file("shield-s2", &logs)];
    send_files(&laptop, "Logs", &files).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;

    assert!(crate::session::consent::revoke(&grizzly.log, CLEM_THERE, "lou").unwrap());
    let next = deliver(&grizzly, wire_with("far-after-revoke", json!([])))
        .await
        .unwrap();
    assert_eq!(next["delivery"], "held", "the Always is gone");

    gate.add_permits(10);
    until("the item is back on its card", || {
        lous(&grizzly)
            .iter()
            .any(|item| item.id == id && item.held && !item.fetching)
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(
        held_under(&grizzly, &id),
        None,
        "what was fetched is let go of"
    );
    assert_eq!(fetches.asked().len(), 2, "nothing more is asked");
    assert_eq!(received(&grizzly, "lou"), []);
    assert_eq!(crate::store::inbox::received(&grizzly.log, "lou"), []);
    assert_eq!(cards(&grizzly, "lou").len(), 1, "one card, for both items");

    answer_card(&grizzly, "lou", "allow").await;
    until("Lou has it", || {
        lous(&grizzly)
            .iter()
            .any(|item| item.id == id && !item.held)
    })
    .await;
    assert_eq!(fetches.asked()[2].at, 0, "fetched again from the start");
    assert_eq!(
        received(&grizzly, "lou"),
        [(Path::new("clementine@laptop-desk").join(&files[0]), logs)]
    );
}

/// S3 (Shield), C1. "Take messages" off and on again inside one piece's
/// round trip: off lets go of what was fetched, and the piece that comes
/// after is not appended to the emptied file; the fetch starts over from
/// what is on disk and the item lands whole, not dropped.
#[tokio::test]
async fn off_and_on_inside_one_piece_starts_the_fetch_over_and_lands_the_item() {
    let (laptop, grizzly) = pair("shield-s3");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    let logs = big();
    let files = [a_file("shield-s3", &logs)];
    send_files(&laptop, "Logs", &files).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;

    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
    grizzly.take_messages(LAPTOP, true, false).await.unwrap();
    gate.add_permits(10);
    until("it ends one way or the other", || {
        let item = only_item(&grizzly);
        !item.held || item.state == InboxState::Closed
    })
    .await;
    let item = only_item(&grizzly);
    assert_ne!(item.state, InboxState::Closed, "{:?}", item.reason);
    assert!(!item.held);
    assert!(
        fetches.asked().iter().skip(2).any(|fetch| fetch.at == 0),
        "it started over"
    );
    assert_eq!(
        received(&grizzly, "lou"),
        [(Path::new("clementine@laptop-desk").join(&files[0]), logs)]
    );
    assert_eq!(held_under(&grizzly, &item.id), None);
}

/// C3. A fetching item's three days run from when it arrived, which may
/// be long before the person let it in: when they run out, every word says
/// it expired before its files had all arrived, never that its files had
/// three days. What was fetched is let go of.
#[tokio::test]
async fn a_fetching_item_that_expires_says_it_expired_before_its_files_had_all_arrived() {
    let (laptop, grizzly) = pair("files-expired-fetching");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    send_files(&laptop, "Logs", &[a_file("expired-fetching", &big())]).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;
    let later = crate::session::now_ms() + crate::session::inbox::expire_after() + 1_000;
    grizzly.inbox_due(later).await;
    let item = only_item(&grizzly);
    assert_eq!(item.outcome, Some(InboxOutcome::Expired));
    assert_eq!(
        item.reason.as_deref(),
        Some("It expired before its files had all arrived.")
    );
    assert_eq!(held_under(&grizzly, &id), None);
    // The piece in flight comes back, is not written, and the receipt goes.
    gate.add_permits(10);
    until("the laptop is told", || {
        sent_there(&laptop)[0].state == InboxState::Closed
    })
    .await;
    assert_eq!(held_under(&grizzly, &id), None);
    let sent = sent_there(&laptop).remove(0);
    assert_eq!(
        sent.reason.as_deref(),
        Some("It was let in on grizzly, and expired there before its files had all arrived.")
    );
    let notice = kept::of(&laptop.log, "clementine")
        .into_iter()
        .find(|item| item.notice.is_some())
        .unwrap();
    assert!(
        notice.body.contains(
            "was let in on grizzly, but it expired there before its files had all arrived."
        ),
        "{}",
        notice.body
    );
}

/// S4. The builder's untested claim, checked: when a later file cannot be
/// kept, the files already received for the item are removed and the item
/// is dropped. The second file's name and its hundred "(n)" names are
/// taken, so `receive_file` refuses it after the first has landed.
#[tokio::test]
async fn shield_s4_a_later_file_that_cannot_land_takes_the_earlier_ones_back() {
    let (laptop, grizzly) = pair("shield-s4");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let files = [
        a_file("shield-s4-first", b"first"),
        a_file("shield-s4-second", b"second"),
    ];
    let folder = crate::session::files_between::received_dir(grizzly.log.root(), "lou")
        .join("clementine@laptop-desk");
    std::fs::create_dir_all(&folder).unwrap();
    let stem = files[1].strip_suffix(".bin").unwrap();
    std::fs::write(folder.join(&files[1]), b"taken").unwrap();
    for n in 2..=100 {
        std::fs::write(folder.join(format!("{stem} ({n}).bin")), b"taken").unwrap();
    }

    send_files(&laptop, "Two files", &files).await;
    until("the fetch ends", || {
        only_item(&grizzly).state == InboxState::Closed
    })
    .await;
    let item = only_item(&grizzly);
    println!("S4 ended: {:?} {:?}", item.outcome, item.reason);
    assert_eq!(item.outcome, Some(InboxOutcome::Dropped));
    assert!(item.held, "Lou never saw it");
    let there = received(&grizzly, "lou");
    assert_eq!(there.len(), 100, "only what was there before");
    assert!(there.iter().all(|(_, bytes)| bytes == b"taken"));
    assert_eq!(held_under(&grizzly, &item.id), None);
}

/// S5 (Shield), B3. The receiver is deleted while a fetch waits for its
/// channel: the item closes as dropped, its piece is let go of, the start's
/// sweep counts it spent, nothing more is fetched, and the laptop is told
/// once the channel is back, though Lou is no longer on the roster.
#[tokio::test]
async fn a_receiver_deleted_mid_fetch_drops_the_item_lets_its_pieces_go_and_tells_the_sender() {
    let (laptop, grizzly) = pair("shield-s5");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let channel = open_watching(&laptop, &grizzly, &fetches);
    fetches.gate(1);
    send_files(&laptop, "Logs", &[a_file("shield-s5", &big())]).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;
    assert_eq!(held_under(&grizzly, &id), Some(vec!["0".into()]));
    channel.close(&laptop, &grizzly);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    // As `PersonaDelete` does (`wire/commands/persona.rs` `delete_persona`).
    grizzly.invalidate("lou").unwrap();
    grizzly
        .log
        .append(
            &StreamId::Room,
            &json!({"kind": "persona", "id": "lou", "deleted": true}),
        )
        .unwrap();
    grizzly.forget("lou");
    assert!(grizzly.persona("lou").is_err());
    let item = only_item(&grizzly);
    assert_eq!(item.state, InboxState::Closed);
    assert_eq!(item.outcome, Some(InboxOutcome::Dropped));
    assert_eq!(held_under(&grizzly, &id), None, "its piece is let go of");
    assert!(
        grizzly.inbox_spent_keys().contains(&format!("inbox-{id}")),
        "and the start's sweep counts it spent"
    );

    let again = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &again);
    grizzly.forward_to(LAPTOP);
    until("the laptop is told", || {
        sent_there(&laptop)[0].state == InboxState::Closed
    })
    .await;
    assert_eq!(sent_there(&laptop)[0].outcome, Some(InboxOutcome::Dropped));
    assert_eq!(again.asked().len(), 0, "nothing more is fetched");
}

/// B3. A deleted teammate's held item from a linked desk, and one already
/// in its inbox, close too, and each desk hears it.
#[tokio::test]
async fn deleting_a_teammate_closes_what_linked_desks_sent_it_and_tells_them() {
    let (laptop, grizzly) = pair("files-deleted-held");
    let _channel = Channel::open(&laptop, &grizzly);
    send_files(&laptop, "Held", &[a_file("deleted-held", b"figures")]).await;
    until("the card", || cards(&grizzly, "lou").len() == 1).await;
    grizzly.invalidate("lou").unwrap();
    grizzly
        .log
        .append(
            &StreamId::Room,
            &json!({"kind": "persona", "id": "lou", "deleted": true}),
        )
        .unwrap();
    grizzly.forget("lou");
    assert_eq!(only_item(&grizzly).state, InboxState::Closed);
    until("the laptop is told", || {
        sent_there(&laptop)[0].state == InboxState::Closed
    })
    .await;
    let sent = sent_there(&laptop).remove(0);
    assert_eq!(sent.outcome, Some(InboxOutcome::Dropped));
    until("the laptop lets its files go", || {
        held_under(&laptop, &sent.id).is_none()
    })
    .await;
}

/// S6 (Shield), B4. Names. `landing_name` takes out the characters a reader
/// never sees: a right-to-left override that would make `...exe` read as
/// `...pdf` where the name is shown, a zero-width space, a byte-order mark.
/// (Windows' console devices are C5, left for later.)
#[test]
fn a_landing_name_keeps_no_bidi_or_invisible_character() {
    assert_eq!(landing_name("invoice\u{202E}fdp.exe", 0), "invoicefdp.exe");
    assert_eq!(landing_name("\u{200B}", 0), "file-1");
    assert_eq!(landing_name("\u{FEFF}notes.txt", 0), "notes.txt");
    assert_eq!(landing_name("a\u{2066}b\u{2069}.txt", 0), "ab.txt");
    assert_eq!(landing_name(".\u{200D}bashrc", 0), "bashrc");
}

/// S7 (Shield), B5. Lou answers Clementine's question with a file. The
/// answer waits on the laptop for the person's card, and the question is
/// not answered while it waits. The person's no drops the answer unseen and
/// closes the question as dropped, and Clementine is told once, in
/// Hotline's words, that the answer never reached her.
#[tokio::test]
async fn a_declined_answer_with_files_closes_the_question_then_and_tells_the_asker() {
    let (laptop, grizzly) = pair("shield-s7");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let _channel = Channel::open(&laptop, &grizzly);
    TeammateTools::new(&laptop, "clementine")
        .call(
            "send",
            &json!({"to": ["Lou on grizzly"], "title": "Which runner?", "message": "Which runner flakes?"}),
        )
        .await
        .unwrap();
    until("Lou has the question", || lous(&grizzly).len() == 1).await;
    let asked = only_item(&grizzly);
    let report = a_file("shield-s7", b"runner 3, on Tuesdays");
    TeammateTools::new(&grizzly, "lou")
        .call(
            "send",
            &json!({"to": [CLEM_THERE], "message": "Runner 3: the report says why.",
                    "reply_to": asked.id, "files": [report]}),
        )
        .await
        .unwrap();
    let theirs = |laptop: &Room| {
        kept::of(&laptop.log, "clementine")
            .into_iter()
            .find(|item| item.from == LOU_THERE && item.notice.is_none())
    };
    until("held on the laptop", || {
        theirs(&laptop).is_some_and(|item| item.held)
    })
    .await;
    let question = sent_there(&laptop).remove(0);
    assert_ne!(
        question.state,
        InboxState::Closed,
        "not answered while its answer waits for the card"
    );

    answer_card(&laptop, "clementine", "deny").await;
    until("the answer is dropped", || {
        theirs(&laptop).is_some_and(|item| item.state == InboxState::Closed)
    })
    .await;
    let question = sent_there(&laptop).remove(0);
    assert_eq!(question.state, InboxState::Closed);
    assert_eq!(question.outcome, Some(InboxOutcome::Dropped));
    let notices: Vec<InboxItem> = kept::of(&laptop.log, "clementine")
        .into_iter()
        .filter(|item| item.notice.is_some())
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].reply_to.as_deref(), Some(question.id.as_str()));
    assert!(
        notices[0].body.contains(
            "Lou on grizzly answered your item \"Which runner?\" with files, but the answer never reached you: it waited for the person's card here and was not let in."
        ),
        "{}",
        notices[0].body
    );
    assert_eq!(received(&laptop, "clementine"), []);
}

// ---------------------------------------------------------------------------
// With the leftovers merged (Shield's M1 to M4)
// ---------------------------------------------------------------------------

/// Whether `condition` holds within `patience`.
async fn within(patience: std::time::Duration, mut condition: impl FnMut() -> bool) -> bool {
    let until = tokio::time::Instant::now() + patience;
    while tokio::time::Instant::now() < until {
        if condition() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    condition()
}

const PROMPTLY: std::time::Duration = std::time::Duration::from_secs(1);

/// M1. The switch and the unlink wait on the door, and nothing of a fetch
/// holds it: with a piece stuck in flight, a new item is answered, messages
/// go off and on, and the link ends, each at once.
#[tokio::test]
async fn the_door_the_switch_and_the_unlink_never_wait_on_a_fetch_in_flight() {
    let (laptop, grizzly) = pair("files-m1");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    send_files(&laptop, "Logs", &[a_file("m1", &big())]).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;

    let answered =
        tokio::time::timeout(PROMPTLY, deliver(&grizzly, wire_with("m1-door", json!([]))))
            .await
            .expect("the door is free while a piece is in flight")
            .unwrap();
    assert_eq!(answered["delivery"], "in");
    tokio::time::timeout(PROMPTLY, grizzly.take_messages(LAPTOP, false, false))
        .await
        .expect("off waits on no fetch")
        .unwrap();
    tokio::time::timeout(PROMPTLY, grizzly.take_messages(LAPTOP, true, false))
        .await
        .expect("on waits on no fetch")
        .unwrap();
    tokio::time::timeout(PROMPTLY, grizzly.unlinked(LAPTOP))
        .await
        .expect("the unlink waits on no fetch")
        .unwrap();
    gate.add_permits(10);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(received(&grizzly, "lou"), []);
}

/// M2. A fetch in flight at an unlink lands nothing, even once the desks
/// are linked again in the same run and the piece it waited for comes
/// back: the item was closed by the unlink, and what decides is the item
/// and the link record, never a lease captured afresh.
#[tokio::test]
async fn a_fetch_in_flight_at_an_unlink_lands_nothing_even_after_a_relink() {
    let (laptop, grizzly) = pair("files-m2");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    send_files(&laptop, "Logs", &[a_file("m2", &big())]).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;

    grizzly.unlinked(LAPTOP).await.unwrap();
    linked::save(
        &grizzly.log,
        &Record {
            desk_id: LAPTOP.into(),
            name: "laptop".into(),
            dials: false,
            key: Some("a-key".to_string()),
            teammates: Vec::new(),
            paused: false,
            called: None,
            whole: false,
            asked_at: None,
            declined_at: None,
            asking: false,
            unconfirmed: None,
            ask_open: false,
            found: false,
            endpoints: None,
        },
    )
    .unwrap();
    let again = Arc::new(Fetches::default());
    let _relinked = open_watching(&laptop, &grizzly, &again);
    gate.add_permits(10);
    grizzly.forward_to(LAPTOP);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let item = only_item(&grizzly);
    assert_eq!(item.state, InboxState::Closed);
    assert_eq!(item.outcome, Some(InboxOutcome::Dropped));
    assert_eq!(
        held_under(&grizzly, &id),
        None,
        "the piece in flight is not written"
    );
    assert_eq!(received(&grizzly, "lou"), []);
    assert_eq!(again.asked(), [], "nothing is fetched on the new link");
}

/// M3. An answer with files naming a question still waiting on the laptop
/// (never delivered, so never asked there) meets the card, as one without
/// files does, and answers nothing: the person's no leaves the question as
/// it was, with no notice.
#[tokio::test]
async fn an_answer_with_files_naming_an_item_still_waiting_here_meets_the_card_and_settles_nothing()
{
    let (laptop, grizzly) = pair("files-m3");
    Channel::open(&laptop, &grizzly).close(&laptop, &grizzly);
    TeammateTools::new(&laptop, "clementine")
        .call(
            "send",
            &json!({"to": ["Lou on grizzly"], "title": "Which runner?", "message": "Which?"}),
        )
        .await
        .unwrap();
    let question = sent_there(&laptop).remove(0);
    assert_eq!(
        question.crossing,
        Some(crate::contract::InboxCrossing::Waiting)
    );
    // Grizzly's roster, as a channel would publish it, without the channel
    // that would carry the question.
    laptop
        .federation_roster(
            GRIZZLY,
            grizzly.federation_roster_entries(LAPTOP),
            linked::FEATURES.iter().map(ToString::to_string).collect(),
            Some(crate::contract::LinkSide::On),
        )
        .unwrap();
    let frame = json!({"kind": "item", "id": "m3-answer", "fromPersonaId": "lou",
        "to": "clementine", "title": "Re: Which runner?", "body": "Runner 3.",
        "wants": "nothing", "replyTo": question.id,
        "files": [{"name": "report.txt", "size": 3, "sha256": sha(b"abc")}]});
    let delivery: LinkedDelivery = serde_json::from_value(frame).unwrap();
    let answer = laptop.federation_deliver(GRIZZLY, delivery).await.unwrap();
    assert_eq!(answer["delivery"], "held", "{answer}");
    let held = kept::of(&laptop.log, "clementine").remove(0);
    assert!(held.held, "it does not ride the question's grant");
    assert_eq!(
        sent_there(&laptop)[0].state,
        question.state,
        "and answers nothing while it waits"
    );
    answer_card(&laptop, "clementine", "deny").await;
    until("the answer is dropped", || {
        kept::of(&laptop.log, "clementine")[0].state == InboxState::Closed
    })
    .await;
    let question_now = sent_there(&laptop).remove(0);
    assert_eq!(
        question_now.state, question.state,
        "the question is as it was"
    );
    assert!(
        kept::of(&laptop.log, "clementine")
            .iter()
            .all(|item| item.notice.is_none()),
        "and nobody is told it was answered"
    );
}

fn enrol_on(room: &Room, id: &str, name: &str) {
    let mut one = persona(id);
    one.name = name.into();
    enrol(&room.log, &one);
}

/// An item from `from` on the laptop to `to` on grizzly, naming a file.
fn wire_from(id: &str, from: &str, to: &str) -> Value {
    json!({"kind": "item", "id": id, "fromPersonaId": from, "to": to,
           "title": "Figures", "body": "the figures", "wants": "answer",
           "files": [{"name": "figures.csv", "size": 3, "sha256": sha(b"abc")}]})
}

/// M4. Three cards from the laptop are up; a fourth held item waits for one
/// to come down. Each new way stage 2 ends a held item's wait still wakes
/// it: the person's yes on an item with files (which goes on to fetch, not
/// in), and the receiver of another card deleted. The fourth card is up at
/// once, not at the end of its wait.
#[tokio::test]
async fn a_card_freed_by_a_yes_to_files_or_a_deleted_receiver_raises_the_next_at_once() {
    for ending in ["yes", "deleted"] {
        let (laptop, grizzly) = pair(&format!("files-m4-{ending}"));
        for sender in ["c0", "c1", "c2", "c3"] {
            enrol_on(&laptop, sender, &format!("Sender {sender}"));
        }
        enrol_on(&grizzly, "mo", "Mo");
        let _channel = Channel::open(&laptop, &grizzly);
        for (id, from, to) in [
            ("m4-0", "c0", "lou"),
            ("m4-1", "c1", "lou"),
            ("m4-2", "c2", "mo"),
        ] {
            let answer = deliver(&grizzly, wire_from(id, from, to)).await.unwrap();
            assert_eq!(answer["delivery"], "held", "{ending}: {answer}");
        }
        until("three cards", || {
            cards(&grizzly, "lou").len() + cards(&grizzly, "mo").len() == 3
        })
        .await;
        let answer = deliver(&grizzly, wire_from("m4-3", "c3", "lou"))
            .await
            .unwrap();
        assert_eq!(answer["delivery"], "held");
        // Long enough for the fourth to be told to wait, well inside its wait.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(
            cards(&grizzly, "lou").len(),
            2,
            "{ending}: the fourth waits"
        );

        if ending == "yes" {
            answer_card(&grizzly, "mo", "allow").await;
        } else {
            grizzly.invalidate("mo").unwrap();
            grizzly
                .log
                .append(
                    &StreamId::Room,
                    &json!({"kind": "persona", "id": "mo", "deleted": true}),
                )
                .unwrap();
            grizzly.forget("mo");
        }
        assert!(
            within(PROMPTLY, || cards(&grizzly, "lou").len() == 3).await,
            "{ending}: the fourth card is raised at once"
        );
    }
}

/// F1 (Shield's P3, final pass). The unlink waits for the policy lock with
/// the record still here, and a teammate's send to that desk made in that
/// wait is kept waiting. Once the record is gone the unlink closes it too,
/// as dropped with why, so nothing is left open for a desk no longer
/// linked, and its sender is told at its next turn.
#[tokio::test]
async fn a_send_made_while_an_unlink_waits_for_the_policy_lock_is_closed_by_the_unlink() {
    let (laptop, grizzly) = pair("files-f1");
    // Grizzly knows the laptop's teammates, as after any channel.
    grizzly
        .federation_roster(
            LAPTOP,
            laptop.federation_roster_entries(GRIZZLY),
            linked::FEATURES.iter().map(ToString::to_string).collect(),
            Some(crate::contract::LinkSide::On),
        )
        .unwrap();
    let policy = grizzly.policy_update_lock();
    let held = policy.lock().await;
    let ending = tokio::spawn({
        let grizzly = grizzly.clone();
        async move { grizzly.unlinked(LAPTOP).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(
        linked::record(&grizzly.log, LAPTOP).is_some(),
        "the record is still here while the unlink waits"
    );
    let said = TeammateTools::new(&grizzly, "lou")
        .call(
            "send",
            &json!({"to": [CLEM_THERE], "title": "Late", "message": "sent during the unlink"}),
        )
        .await
        .unwrap();
    assert!(said.contains("not delivered yet"), "{said}");
    drop(held);
    ending.await.unwrap().unwrap();
    assert!(linked::record(&grizzly.log, LAPTOP).is_none());
    let left = kept::of(&grizzly.log, CLEM_THERE);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].state, InboxState::Closed, "closed by the unlink");
    assert_eq!(left[0].outcome, Some(InboxOutcome::Dropped));
    assert_eq!(
        left[0].reason.as_deref(),
        Some("laptop isn't linked any more.")
    );
    assert!(
        left[0].receipts.len() > usize::try_from(left[0].sender_told).unwrap(),
        "its sender has news to be told at its next turn"
    );
}

/// B2's other half (Shield's P2, final pass): the receiver moves to another
/// footing mid-fetch. The Always no longer covers it, so the item goes back
/// to the card, what was fetched is let go of, and nothing lands.
#[tokio::test]
async fn a_receiver_that_moves_footing_mid_fetch_sends_the_item_back_to_the_card() {
    let (laptop, grizzly) = pair("files-footing");
    grizzly.allow_sender("lou", CLEM_THERE).unwrap();
    let fetches = Arc::new(Fetches::default());
    let _channel = open_watching(&laptop, &grizzly, &fetches);
    let gate = fetches.gate(1);
    send_files(&laptop, "Logs", &[a_file("footing", &big())]).await;
    until("the second piece is asked", || fetches.asked().len() == 2).await;
    let id = only_item(&grizzly).id;

    let mut moved = grizzly.persona("lou").unwrap();
    let before = crate::session::consent::footing(&moved);
    moved.backend_id = if before == "codex" { "claude" } else { "codex" }.into();
    crate::room::append_persona(&grizzly.log, &moved).unwrap();
    assert_ne!(
        crate::session::consent::footing(&grizzly.persona("lou").unwrap()),
        before
    );

    gate.add_permits(10);
    until("the item is back on its card", || {
        lous(&grizzly)
            .iter()
            .any(|item| item.id == id && item.held && !item.fetching)
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(held_under(&grizzly, &id), None);
    assert_eq!(fetches.asked().len(), 2, "nothing more is asked");
    assert_eq!(received(&grizzly, "lou"), []);
    assert_ne!(only_item(&grizzly).state, InboxState::Closed);
}

/// B4, completed (Shield's P4, final pass). A landing name keeps no
/// direction control, zero-width character or tag, and no character that
/// draws nothing: the Hangul fillers and the blank braille cell go too, so
/// a name is never blank to the eye and `invoice.pdf` padded with blanks
/// before `.exe` reads as the `.exe` it is.
#[test]
fn a_landing_name_keeps_no_character_that_draws_nothing() {
    assert_eq!(
        landing_name("a\u{061C}b\u{200E}c\u{200F}d.txt", 0),
        "abcd.txt"
    );
    assert_eq!(
        landing_name("a\u{2067}b\u{2068}c\u{202B}d.txt", 0),
        "abcd.txt"
    );
    assert_eq!(landing_name("a\u{E0041}\u{E007F}b.txt", 0), "ab.txt");
    assert_eq!(landing_name("a\u{2028}b\u{2029}c.txt", 0), "a b c.txt");
    assert_eq!(landing_name("\u{3164}", 0), "file-1");
    assert_eq!(landing_name("\u{115F}\u{1160}\u{FFA0}", 2), "file-3");
    assert_eq!(
        landing_name("invoice.pdf\u{2800}\u{2800}\u{2800}.exe", 0),
        "invoice.pdf.exe"
    );
    assert_eq!(linked::plain("Lou\u{3164}\u{2800}", 100), "Lou");
}
