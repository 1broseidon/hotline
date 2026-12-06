//! A `send` that raised a first-contact card waits for the person's answer,
//! briefly, so the teammate's one message about it is true
//! (`docs/design/agent-inbox.md`, The tools): yes in time is "in inbox" as a
//! send that needed no card says it, no is "declined" with nothing sent,
//! and no answer by the wait's end is "not sent yet". The wait ends with the
//! call, leaves the card and the item as they were, and holds up nobody
//! else's inbox or the card's own answer.

use super::*;
use hotline_voice::cards::Card;

/// Ada works in her own folders; Bob has the whole machine, more than she
/// has, so her items to him wait on the person's card; Cy works in her own
/// folders as Ada does, so either reaches her without one.
fn up(name: &str) -> Arc<Room> {
    let log = scratch(name);
    enrol(&log, &named("ada", "Ada", None));
    enrol(&log, &named("bob", "Bob", Some(Reach::Machine)));
    enrol(&log, &named("cy", "Cy", None));
    Room::with_agents(log, Arc::new(DeskKeys), Fake::new(replies()))
}

/// Ada's `send`, called as her agent calls it, on a task of its own so the
/// test can answer the card it waits on.
fn sending(room: &Arc<Room>, arguments: Value) -> tokio::task::JoinHandle<Result<Value, String>> {
    let room = room.clone();
    tokio::spawn(async move { tool(&room, "ada", "send", arguments).await })
}

/// The first-contact card up on Ada's tape, by its request id, once it is.
async fn card(room: &Room) -> String {
    let open = || {
        room.tape("ada").into_iter().find(|event| {
            event["kind"] == "permission"
                && event["requestId"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(crate::session::peers::COLLAB_REQUEST_PREFIX))
                && event.get("decision").is_none()
        })
    };
    until("the first-contact card", || open().is_some()).await;
    open().unwrap()["requestId"].as_str().unwrap().to_string()
}

fn still_up(room: &Room, request: &str) -> bool {
    room.tape("ada")
        .iter()
        .any(|event| event["requestId"] == request && event.get("decision").is_none())
}

fn id_of(sent: &Value, at: usize) -> String {
    sent["sent"][at]["id"].as_str().unwrap().to_string()
}

fn note_of(sent: &Value) -> String {
    sent["note"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_yes_inside_the_wait_says_in_inbox_as_a_send_without_a_card_does_and_lands_once() {
    let room = up("held-yes");
    let send = sending(
        &room,
        json!({"to": ["bob"], "title": "Psst", "message": "the secret"}),
    );
    let request = card(&room).await;
    assert!(!send.is_finished(), "the send waits on the card");
    room.answer_permission("ada", &request, "allow")
        .await
        .unwrap();
    let sent = send.await.unwrap().unwrap();
    assert_eq!(sent["delivery"], "Bob: in inbox", "{sent}");
    assert_eq!(sent["sent"][0]["delivery"], "in inbox");
    assert_eq!(note_of(&sent), format!("Bob: in inbox. {IN_INBOX}"));

    // The same words a send that needed no card says.
    let unheld = tool(&room, "ada", "send", json!({"to": ["cy"], "title": "Hi"}))
        .await
        .unwrap();
    assert_eq!(note_of(&unheld), format!("Cy: in inbox. {IN_INBOX}"));

    let id = id_of(&sent, 0);
    let landed = item(&room, "bob", &id);
    assert!(!landed.held);
    assert_eq!(
        states(&landed)
            .iter()
            .filter(|state| **state == InboxState::New)
            .count(),
        1,
        "it landed once"
    );
    assert_eq!(
        kept::received(&room.log, "bob")
            .iter()
            .filter(|item| item.id == id)
            .count(),
        1
    );
    assert_eq!(
        landed.sender_told, 1,
        "the result told Ada, so her next turn does not"
    );
}

#[tokio::test(start_paused = true)]
async fn a_no_says_declined_and_nothing_lands() {
    let room = up("held-no");
    let send = sending(
        &room,
        json!({"to": ["bob"], "title": "Psst", "message": "the secret"}),
    );
    let request = card(&room).await;
    room.answer_permission("ada", &request, "deny")
        .await
        .unwrap();
    let sent = send.await.unwrap().unwrap();
    assert_eq!(sent["delivery"], "Bob: not sent, the person declined");
    assert_eq!(
        note_of(&sent),
        "Bob: not sent, the person declined. The person declined your reaching Bob: nothing was sent to them, and the item was closed as dropped, unseen. Do not send it again, and do not reach Bob another way for it, through another colleague or a file. If you say anything of it, say in one line that you did not send it."
    );
    assert_eq!(kept::received(&room.log, "bob"), [] as [InboxItem; 0]);
    let dropped = item(&room, "bob", &id_of(&sent, 0));
    assert!(dropped.held, "Bob never had it");
    assert_eq!(dropped.outcome, Some(InboxOutcome::Dropped));
    assert_eq!(dropped.sender_told, 1);
    tokio::time::sleep(heard::gather_delay() * 2).await;
    assert!(
        room.session("bob").is_err(),
        "a denied item never started Bob"
    );
    assert_eq!(room.tape("bob"), [] as [Value; 0]);
}

#[tokio::test(start_paused = true)]
async fn both_answer_styles_can_reply_up_in_access_without_a_reverse_grant() {
    let room = up("held-answer-up");
    // Bob's questions reach Ada down in access; she has no grant to ask him.
    let quick = send(&room, "bob", "ada", "Which runner is red?", json!({})).await;
    let sorted = send(&room, "bob", "ada", "Which runner is slow?", json!({})).await;
    let question = item(&room, "ada", &quick);
    let quick_reply = answer_with_send(&room, &question, "Linux is red.").await;
    tool(
        &room,
        "ada",
        "update_inbox",
        json!({"items": [{"id": sorted, "answer": "The Mac is slow."}]}),
    )
    .await
    .unwrap();

    let received = kept::received(&room.log, "bob");
    assert!(received.iter().any(|item| item.id == quick_reply.id));
    assert!(received.iter().any(|item| {
        item.reply_to.as_deref() == Some(sorted.as_str()) && item.wants == InboxWants::Nothing
    }));
    assert_eq!(
        item(&room, "ada", &sorted).outcome,
        Some(InboxOutcome::Answered)
    );
    assert!(
        room.tape("ada")
            .iter()
            .all(|event| event["kind"] != "permission")
    );
}

#[tokio::test(start_paused = true)]
async fn a_reply_to_that_asks_something_up_in_access_still_needs_first_contact() {
    let room = up("held-follow-up");
    let question = send(&room, "bob", "ada", "Which runner is red?", json!({})).await;
    let follow_up = sending(
        &room,
        json!({"to": ["bob"], "message": "Which fleet do you mean?",
            "reply_to": short(&question), "wants": "answer"}),
    );
    let request = card(&room).await;
    assert!(
        !follow_up.is_finished(),
        "the follow-up waits for the person"
    );
    assert_eq!(kept::received(&room.log, "bob"), []);

    room.answer_permission("ada", &request, "deny")
        .await
        .unwrap();
    let denied = follow_up.await.unwrap().unwrap();
    assert_eq!(
        denied["sent"][0]["delivery"],
        "not sent, the person declined"
    );
    assert_eq!(kept::received(&room.log, "bob"), []);
}

/// The person's Stop of the two teammates' exchange takes their card down
/// and drops what waited on it, which is not the person's no on the card:
/// the result says not sent and why, and never that they declined.
#[tokio::test]
async fn a_card_taken_down_unanswered_is_not_told_as_the_persons_no() {
    let room = up("held-stopped");
    let send = sending(&room, json!({"to": ["bob"], "title": "Psst"}));
    card(&room).await;
    room.settle_pair_collaboration("ada", "bob");
    let sent = send.await.unwrap().unwrap();
    assert_eq!(sent["delivery"], "Bob: not sent");
    let note = note_of(&sent);
    assert!(
        note.contains(
            "Nothing was sent to Bob: The person stopped this exchange. The item was closed as dropped, unseen."
        ),
        "{note}"
    );
    assert!(!note.contains("declined"), "{note}");
}

#[tokio::test]
async fn unanswered_when_the_wait_ends_says_not_sent_yet_and_what_to_say() {
    let room = up("held-cap");
    tokio::time::pause();
    let sent = tool(
        &room,
        "ada",
        "send",
        json!({"to": ["bob"], "title": "Psst", "message": "the secret"}),
    )
    .await
    .unwrap();
    assert_eq!(
        sent["delivery"],
        "Bob: not sent yet, waiting on the person's card"
    );
    let note = note_of(&sent);
    assert_eq!(
        note,
        "Bob: not sent yet, waiting on the person's card. Nothing was sent to Bob yet: the person has not yet allowed you to reach them, and a card asks them. Do not say it was sent or delivered. Say one short line that a card needs their answer before you can do what this was for, such as \"A card needs your answer before I can ask Bob.\", and nothing else about it. It goes to Bob by itself once they allow it, and you are told at the start of your next turn; do not send it again. If the person asks where it stands, `read_inbox` with list `sent` says."
    );
    assert!(!note.contains("in inbox"), "{note}");

    // The card and the item outlive the send: a later yes lets it in, and
    // Ada is told at her next turn, not by a result she already had.
    let request = card(&room).await;
    let id = id_of(&sent, 0);
    assert!(item(&room, "bob", &id).held);
    // The start's recovery, which comes round a few seconds after the room
    // opens, finds the item held and the card already waited on: it leaves
    // both alone rather than raising a second card that drops the item.
    room.recover_exchanges().await;
    assert_ne!(item(&room, "bob", &id).state, InboxState::Closed);
    room.answer_permission("ada", &request, "allow")
        .await
        .unwrap();
    until("it lands", || !item(&room, "bob", &id).held).await;
    assert_eq!(item(&room, "bob", &id).sender_told, 0);
}

/// A call turn is told the call announces the card, so it says nothing of
/// the card beyond waiting: the person would hear it twice.
#[tokio::test]
async fn on_a_call_the_held_note_leaves_the_card_to_the_call() {
    let room = up("held-call");
    tokio::time::pause();
    let sending =
        Sending::from_arguments(&json!({"to": ["bob"], "title": "Psst", "message": "?"})).unwrap();
    let sent: Value = serde_json::from_str(
        &room
            .send_items("ada", &ThreadId::call("call-1"), &sending, None)
            .await
            .unwrap(),
    )
    .unwrap();
    let note = note_of(&sent);
    assert!(
        note.contains("This turn is on a call, and the call announces the card itself: do not describe the card or read it out, and say at most that you are waiting for their answer."),
        "{note}"
    );
    assert!(!note.contains("Say one short line"), "{note}");
    assert!(
        note.contains("Do not say it was sent or delivered."),
        "{note}"
    );
}

/// What a call says of the card a held send raised: who wants to reach
/// whom, from the wait behind it, never the card's paragraph on access.
#[tokio::test]
async fn a_call_says_the_first_contact_card_short() {
    let room = up("held-spoken");
    let send = sending(&room, json!({"to": ["bob"], "title": "Psst"}));
    let request = card(&room).await;
    let card = Card {
        persona: "ada".into(),
        kind: "permission".into(),
        request,
    };
    let said = room.call_card_notice(&card, false).unwrap();
    assert!(said.answerable);
    assert_eq!(
        said.text,
        "Ada wants to reach Bob. Say yes to allow it this once, or no to decline."
    );
    assert_eq!(
        room.call_card_notice(&card, true).unwrap().text,
        "I want to reach Bob. Say yes to allow it this once, or no to decline."
    );
    send.abort();
}

/// The person's Interrupt, or a stop, ends the agent's call: the wait goes
/// with it at once, and the card and the item stay as they were, so a later
/// yes still lets it in.
#[tokio::test]
async fn ending_the_call_ends_the_wait_and_leaves_the_card_and_the_item() {
    let room = up("held-cancel");
    let send = sending(
        &room,
        json!({"to": ["bob"], "title": "Psst", "message": "the secret"}),
    );
    let request = card(&room).await;
    send.abort();
    assert!(send.await.unwrap_err().is_cancelled());
    let held = kept::of(&room.log, "bob");
    assert_eq!(held.len(), 1);
    assert!(held[0].held && held[0].state != InboxState::Closed);
    assert!(still_up(&room, &request), "the card is still the person's");
    room.answer_permission("ada", &request, "allow")
        .await
        .unwrap();
    until("it lands", || !item(&room, "bob", &held[0].id).held).await;
}

/// While Ada's send waits on the card, a colleague's inbox works as ever,
/// and the card's own answer goes through: the wait holds nothing they need.
#[tokio::test]
async fn a_waiting_send_holds_up_neither_another_teammates_inbox_nor_its_card() {
    let room = up("held-no-block");
    let send = sending(
        &room,
        json!({"to": ["bob"], "title": "Psst", "message": "the secret"}),
    );
    let request = card(&room).await;
    let prompt = Duration::from_secs(5);
    let to_cy = tokio::time::timeout(
        prompt,
        tool(
            &room,
            "bob",
            "send",
            json!({"to": ["cy"], "title": "Lunch?"}),
        ),
    )
    .await
    .expect("Bob's send is not held up")
    .unwrap();
    assert_eq!(to_cy["delivery"], "Cy: in inbox");
    let listed = tokio::time::timeout(prompt, tool(&room, "cy", "read_inbox", json!({})))
        .await
        .expect("Cy's inbox is not held up")
        .unwrap();
    assert_eq!(listed["items"].as_array().unwrap().len(), 1, "{listed}");
    tokio::time::timeout(
        prompt,
        tool(
            &room,
            "cy",
            "update_inbox",
            json!({"items": [{"id": id_of(&to_cy, 0), "state": "closed", "outcome": "noted"}]}),
        ),
    )
    .await
    .expect("Cy's sorting is not held up")
    .unwrap();
    assert!(!send.is_finished(), "Ada's send still waits");
    tokio::time::timeout(prompt, room.answer_permission("ada", &request, "allow"))
        .await
        .expect("the card's answer is not held up")
        .unwrap();
    let sent = tokio::time::timeout(prompt, send)
        .await
        .expect("the answer ends the wait")
        .unwrap()
        .unwrap();
    assert_eq!(sent["delivery"], "Bob: in inbox");
}

/// A send to several waits on the one card it raised and says each
/// recipient's line: in for the one who needed no card, declined for the
/// one the person said no to.
#[tokio::test]
async fn a_group_send_with_one_held_recipient_says_each_ones_line() {
    let room = up("held-group");
    let send = sending(
        &room,
        json!({"to": ["cy", "bob"], "title": "Standup moved", "message": "To ten."}),
    );
    let request = card(&room).await;
    assert!(!item(&room, "cy", &kept::received(&room.log, "cy")[0].id).held);
    room.answer_permission("ada", &request, "deny")
        .await
        .unwrap();
    let sent = send.await.unwrap().unwrap();
    assert_eq!(
        sent["delivery"],
        "Cy: in inbox · Bob: not sent, the person declined"
    );
    assert_eq!(sent["sent"][0]["delivery"], "in inbox");
    assert_eq!(sent["sent"][1]["delivery"], "not sent, the person declined");
    let note = note_of(&sent);
    assert!(
        note.starts_with(&format!(
            "Cy: in inbox · Bob: not sent, the person declined. {IN_INBOX} The person declined your reaching Bob:"
        )),
        "{note}"
    );
    assert_eq!(kept::received(&room.log, "bob"), [] as [InboxItem; 0]);
}

/// The items Ada sent Bob that still wait on the person's card.
fn held_for_bob(room: &Room) -> Vec<InboxItem> {
    crate::store::inbox::of(&room.log, "bob")
        .into_iter()
        .filter(|kept| kept.from == "ada" && kept.held && kept.state != InboxState::Closed)
        .collect()
}

/// Every card on Ada's tape still waiting, by request id.
fn open_cards(room: &Room) -> Vec<String> {
    room.tape("ada")
        .into_iter()
        .filter(|event| event["kind"] == "permission" && event.get("decision").is_none())
        .filter_map(|event| event["requestId"].as_str().map(str::to_string))
        .collect()
}

/// Bob's lease ends for a reason of its own, his Stop: the card is taken
/// down and raised again in its place, and the item still waits on it.
#[tokio::test]
async fn a_lease_that_ends_raises_the_card_again_and_keeps_the_item() {
    let room = up("held-lease-ends");
    let send = sending(&room, json!({"to": ["bob"], "title": "Psst"}));
    let request = card(&room).await;
    room.stop("bob").unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    until("the card stands again", || still_up(&room, &request)).await;
    assert_eq!(held_for_bob(&room).len(), 1, "the item is kept");
    room.answer_permission("ada", &request, "allow")
        .await
        .unwrap();
    until("it lands", || held_for_bob(&room).is_empty()).await;
    assert_eq!(send.await.unwrap().unwrap()["delivery"], "Bob: in inbox");
}

/// A held item waits on its card as long as it is held, not the ten
/// minutes a request that is no inbox item waits: past them the item is
/// still held, the card still up, and an Allow then lets it in.
#[tokio::test(start_paused = true)]
async fn a_held_item_waits_on_its_card_past_ten_minutes() {
    let room = up("held-past-ten");
    let send = sending(&room, json!({"to": ["bob"], "title": "Psst"}));
    let request = card(&room).await;
    send.await.unwrap().unwrap();
    tokio::time::advance(crate::session::HUMAN_DEADLINE + std::time::Duration::from_secs(60)).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(held_for_bob(&room).len(), 1, "still held");
    assert!(still_up(&room, &request), "the card is still up");
    room.answer_permission("ada", &request, "allow")
        .await
        .unwrap();
    until("it lands", || held_for_bob(&room).is_empty()).await;
}

/// Ada's Always for Bob is taken away while the files her send carries are
/// being staged: the grant is read again as the item is delivered, so it
/// waits on the person's card, held, rather than landing on the answer
/// read before the Revoke.
#[tokio::test(start_paused = true)]
async fn a_revoke_while_the_files_are_staged_holds_the_item_for_the_card() {
    let room = up("held-revoked-staging");
    room.allow_sender("bob", "ada").unwrap();
    let file = format!("held-revoked-staging-{}.txt", std::process::id());
    std::fs::write(std::env::temp_dir().join(&file), "the notes").unwrap();
    let (reached, release) = (
        Arc::new(tokio::sync::Semaphore::new(0)),
        Arc::new(tokio::sync::Semaphore::new(0)),
    );
    *crate::session::lock(&room.staged_hold) = Some((reached.clone(), release.clone()));
    let send = sending(
        &room,
        json!({"to": ["bob"], "title": "Notes", "files": [file]}),
    );
    reached.acquire().await.unwrap().forget();
    assert!(crate::session::consent::revoke(&room.log, "ada", "bob").unwrap());
    release.add_permits(1);

    let sent = send.await.unwrap().unwrap();
    assert_ne!(sent["delivery"], "Bob: in inbox", "{sent}");
    assert_eq!(held_for_bob(&room).len(), 1, "held for the card");
    assert_eq!(
        crate::store::inbox::received(&room.log, "bob"),
        [] as [InboxItem; 0],
        "nothing reached Bob"
    );
    card(&room).await;
}

/// A second item from Ada to Bob while the card is up joins it: one card,
/// whose Allow lets both in, and whose Deny drops both.
#[tokio::test]
async fn a_second_item_joins_the_card_and_its_answer_is_both_ones() {
    for (answer, lands) in [("allow", true), ("deny", false)] {
        let room = up(&format!("held-joins-{answer}"));
        let first = sending(&room, json!({"to": ["bob"], "title": "One"}));
        let request = card(&room).await;
        let second = sending(&room, json!({"to": ["bob"], "title": "Two"}));
        until("both are held", || held_for_bob(&room).len() == 2).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(
            open_cards(&room),
            std::slice::from_ref(&request),
            "{answer}: one card"
        );
        let items: Vec<String> = held_for_bob(&room)
            .into_iter()
            .map(|kept| kept.id)
            .collect();
        room.answer_permission("ada", &request, answer)
            .await
            .unwrap();
        for sent in [first, second] {
            let sent = sent.await.unwrap().unwrap();
            let expected = if lands {
                "Bob: in inbox"
            } else {
                "Bob: not sent, the person declined"
            };
            assert_eq!(sent["delivery"], expected, "{answer}");
        }
        for id in items {
            let kept = item(&room, "bob", &id);
            assert_eq!(!kept.held, lands, "{answer}");
            assert_eq!(kept.state == InboxState::Closed, !lands, "{answer}");
        }
    }
}

/// Five items from Ada wait on the person for Bob; a sixth is refused at
/// once and nothing is kept or staged for it.
#[tokio::test]
async fn the_sixth_held_item_is_refused_and_nothing_is_staged_for_it() {
    let room = up("held-five");
    let mut sends = Vec::new();
    for n in 0..5 {
        sends.push(sending(
            &room,
            json!({"to": ["bob"], "title": format!("Item {n}")}),
        ));
        let held = n + 1;
        until("it is held", || held_for_bob(&room).len() == held).await;
    }
    let file = format!("held-five-{}.txt", std::process::id());
    std::fs::write(std::env::temp_dir().join(&file), "one too many").unwrap();
    let staged =
        || std::fs::read_dir(room.log.root().join("files-between")).map_or(0, Iterator::count);
    let before = staged();
    let refused = tool(
        &room,
        "ada",
        "send",
        json!({"to": ["bob"], "title": "Item 5", "files": [file]}),
    )
    .await
    .unwrap_err();
    assert!(
        refused.contains("5 items to Bob already wait on the person's answer to a card")
            && refused.contains("Do not send it again"),
        "{refused}"
    );
    assert_eq!(held_for_bob(&room).len(), 5);
    assert_eq!(crate::store::inbox::of(&room.log, "bob").len(), 5);
    assert_eq!(staged(), before, "nothing is staged for it");
    assert_eq!(open_cards(&room).len(), 1, "still one card");
}

/// Bob moves to another agent while the card is up: an answer given on the
/// card as it stood records no Always and lets nothing in, and the card is
/// raised again in the new words.
#[tokio::test]
async fn the_receiver_moving_while_the_card_is_up_raises_it_again_and_the_old_answer_records_nothing()
 {
    let room = up("held-moved");
    let _send = sending(&room, json!({"to": ["bob"], "title": "Psst"}));
    let request = card(&room).await;
    let mut bob = room.persona("bob").unwrap();
    bob.backend_id = "claude-acp".into();
    crate::room::append_persona(&room.log, &bob).unwrap();
    let refused = room
        .answer_permission("ada", &request, "allow_always")
        .await
        .unwrap_err();
    assert!(
        refused.contains("Bob moved while this card was up"),
        "{refused}"
    );
    let room_stream = room.log.load(&crate::log::StreamId::Room);
    assert!(
        crate::session::consent::always_for(&room_stream, &room.persona("bob").unwrap()).is_empty(),
        "no footing recorded"
    );
    until("the card is raised again in the new words", || {
        open_card_saying(&room, "Bob runs on Claude Code").is_some()
    })
    .await;
    assert_eq!(held_for_bob(&room).len(), 1);

    // Moved again the way the window moves a teammate, which restarts it:
    // the card changes at once.
    let policy = room.policy_update_lock();
    {
        let _held = policy.lock().await;
        room.invalidate("bob").unwrap();
        let mut bob = room.persona("bob").unwrap();
        bob.backend_id = "codex-acp".into();
        crate::room::append_persona(&room.log, &bob).unwrap();
    }
    room.reattach("bob").await.unwrap();
    until("the card says Codex", || {
        open_card_saying(&room, "Bob runs on Codex").is_some()
    })
    .await;
}

/// The card up on Ada's tape whose words say `words`, by request id.
fn open_card_saying(room: &Room, words: &str) -> Option<String> {
    room.tape("ada")
        .into_iter()
        .filter(|event| event["kind"] == "permission" && event.get("decision").is_none())
        .find(|event| {
            event["title"]
                .as_str()
                .is_some_and(|title| title.contains(words))
        })
        .and_then(|event| event["requestId"].as_str().map(str::to_string))
}

/// Raised again in new words, the card is a new card: an Always pressed on
/// the old words after that moment records nothing, on either footing, and
/// the new card still waits with the item behind it. A card that comes
/// down and goes up on the same footing keeps its id
/// (`a_lease_that_ends_raises_the_card_again_and_keeps_the_item`).
#[tokio::test]
async fn an_answer_on_the_old_words_after_the_card_is_raised_again_records_nothing() {
    let room = up("held-late-answer");
    let _send = sending(&room, json!({"to": ["bob"], "title": "Psst"}));
    let request = card(&room).await;
    let policy = room.policy_update_lock();
    {
        let _held = policy.lock().await;
        room.invalidate("bob").unwrap();
        let mut bob = room.persona("bob").unwrap();
        bob.backend_id = "claude-acp".into();
        crate::room::append_persona(&room.log, &bob).unwrap();
    }
    room.reattach("bob").await.unwrap();
    until("the card is raised again in the new words", || {
        open_card_saying(&room, "Bob runs on Claude Code").is_some()
    })
    .await;
    let raised = open_card_saying(&room, "Bob runs on Claude Code").unwrap();
    assert_ne!(raised, request, "a new card for the new words");

    let refused = room
        .answer_permission("ada", &request, "allow_always")
        .await
        .unwrap_err();
    assert!(refused.contains("no longer waiting"), "{refused}");
    let room_stream = room.log.load(&crate::log::StreamId::Room);
    assert!(
        crate::session::consent::always_for(&room_stream, &room.persona("bob").unwrap()).is_empty(),
        "no footing recorded"
    );
    assert!(still_up(&room, &raised), "the new card still waits");
    assert_eq!(held_for_bob(&room).len(), 1);
}

/// A held item expires three days after it was sent: closed as expired,
/// its card taken down, and its sender told once by Hotline's notice.
#[tokio::test]
async fn a_held_item_expires_at_three_days_with_exactly_one_notice() {
    let room = up("held-expires");
    let _send = sending(&room, json!({"to": ["bob"], "title": "Psst"}));
    let request = card(&room).await;
    let id = held_for_bob(&room)[0].id.clone();
    let sent_at = item(&room, "bob", &id).ts;
    room.inbox_due(sent_at + crate::session::inbox::expire_after() - 1)
        .await;
    assert!(item(&room, "bob", &id).held, "not yet");
    assert!(still_up(&room, &request));

    let due = sent_at + crate::session::inbox::expire_after();
    room.inbox_due(due).await;
    room.inbox_due(due + 1).await;
    let expired = item(&room, "bob", &id);
    assert_eq!(expired.state, InboxState::Closed);
    assert_eq!(expired.outcome, Some(InboxOutcome::Expired));
    until("the card is taken down", || !still_up(&room, &request)).await;
    let notices: Vec<InboxItem> = crate::store::inbox::of(&room.log, "ada")
        .into_iter()
        .filter(|kept| kept.notice == Some(crate::contract::InboxNotice::Expired))
        .collect();
    assert_eq!(notices.len(), 1, "exactly one notice");
    assert!(
        notices[0]
            .body
            .contains("waited 5 minutes for the person to allow it"),
        "{}",
        notices[0].body
    );
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!still_up(&room, &request), "not raised again");
}

/// B5 (Shield's S7, at home). Bob asks Ada; Ada answers with a file, which
/// does not ride the question's grant and waits on the person's card. Bob's
/// question is not answered while it waits; the person's yes lands the
/// answer and answers it; their no closes it as dropped, and Bob is told in
/// Hotline's words that the answer never reached him.
#[tokio::test]
async fn a_held_answer_with_files_answers_the_question_only_once_it_lands() {
    for (answer, lands) in [("allow", true), ("deny", false)] {
        let room = up(&format!("held-answer-files-{answer}"));
        let asked = send(&room, "bob", "ada", "Which runner?", json!({})).await;
        let file = format!("held-answer-{answer}-{}.txt", std::process::id());
        std::fs::write(std::env::temp_dir().join(&file), "runner 3").unwrap();
        let replying = sending(
            &room,
            json!({"to": ["bob"], "message": "Runner 3, see the file.", "reply_to": asked, "files": [file]}),
        );
        let request = card(&room).await;
        assert_ne!(
            item(&room, "ada", &asked).state,
            InboxState::Closed,
            "{answer}: not answered while its answer waits"
        );
        room.answer_permission("ada", &request, answer)
            .await
            .unwrap();
        replying.await.unwrap().unwrap();
        let question = item(&room, "ada", &asked);
        let notices: Vec<InboxItem> = crate::store::inbox::of(&room.log, "bob")
            .into_iter()
            .filter(|kept| {
                kept.notice.is_some() && kept.reply_to.as_deref() == Some(asked.as_str())
            })
            .collect();
        if lands {
            assert_eq!(question.outcome, Some(InboxOutcome::Answered));
            assert_eq!(notices, [] as [InboxItem; 0]);
        } else {
            assert_eq!(question.state, InboxState::Closed);
            assert_eq!(question.outcome, Some(InboxOutcome::Dropped));
            assert_eq!(notices.len(), 1, "{notices:?}");
            assert!(
                notices[0].body.contains("Ada answered your item \"Which runner?\" with files, but the answer never reached you: it waited for the person's card here and was not let in."),
                "{}",
                notices[0].body
            );
        }
    }
}
