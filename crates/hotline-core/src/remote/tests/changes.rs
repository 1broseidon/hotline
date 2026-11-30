//! A change a phone asked for is the desk's to finish once taken, its wire closed or not.
use super::*;
use std::sync::atomic::Ordering;

/// Sends `frame` and reads until its answer.
async fn asked(socket: &mut PhoneSocket, frame: Value) -> Value {
    let id = frame["id"].clone();
    send(socket, frame).await;
    tokio::time::timeout(ANSWER, async {
        loop {
            let heard = read(socket).await;
            if heard["id"] == id {
                return heard;
            }
        }
    })
    .await
    .expect("the desk answers")
}

/// A phone's wire, past its hello.
async fn wire(h: &Harness, phone: &TestPhone) -> PhoneSocket {
    let mut socket = h.socket(&phone.private).await.unwrap();
    assert_eq!(read(&mut socket).await["type"], "hello");
    socket
}

/// The phone put away: its wire drops, and the desk has let it go.
async fn put_away(h: &Harness, socket: PhoneSocket) {
    drop(socket);
    until("the desk let the wire go", || {
        h.remote.admission.counts() == (0, 0)
    })
    .await;
}

/// Sends `frame` until its command is held, saying what the desk answered if it answers first.
async fn held_at(socket: &mut PhoneSocket, held: &Held, frame: Value) {
    send(socket, frame).await;
    tokio::time::timeout(ANSWER, async {
        tokio::select! {
            () = held.entered.cancelled() => {}
            heard = read(socket) => panic!("answered before it was held: {heard}"),
        }
    })
    .await
    .expect("the command was held");
}

async fn until(what: &str, done: impl Fn() -> bool) {
    tokio::time::timeout(ANSWER, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

/// True when the held command went on past its release, false when it was dropped while held.
async fn went_on(held: &Held) -> bool {
    tokio::time::timeout(ANSWER, async {
        loop {
            if held.done() > 0 {
                return true;
            }
            if held.dropped.is_cancelled() {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the held command went on or was dropped")
}

async fn teammate(socket: &mut PhoneSocket, name: &str) -> String {
    let created = asked(
        socket,
        json!({"id":0,"cmd":"mobile.persona_create","params":{"requestId":Uuid::new_v4(),"name":name}}),
    )
    .await;
    assert_eq!(created["ok"], true, "{created}");
    created["result"]["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_computer_turned_off_from_a_phone_put_away_mid_stop_still_places_the_teammates_restart() {
    let (h, room) = Harness::with_computer().await;
    let grant = h.pair().await;
    let mut phone = wire(&h, &grant).await;
    let ada = teammate(&mut phone, "Ada").await;
    let on = asked(
        &mut phone,
        json!({"id":1,"cmd":"mobile.persona_computer","params":{"id":ada,"enabled":true}}),
    )
    .await;
    assert_eq!(on["ok"], true, "{on}");
    let restarts = room.reattached.lock().unwrap().len();
    let held = room.hold();
    let off = json!({"id":2,"cmd":"mobile.persona_computer","params":{"id":ada,"enabled":false}});
    held_at(&mut phone, &held, off.clone()).await;
    put_away(&h, phone).await;
    held.release.cancel();
    assert!(
        went_on(&held).await,
        "the stop's wait was dropped with the wire, so the teammate's restart is never placed"
    );
    until("the teammate's restart was placed", || {
        room.reattached.lock().unwrap().len() > restarts
    })
    .await;
    // Back on the desk, the phone's retry hears what the first got.
    let mut back = wire(&h, &grant).await;
    let again = asked(&mut back, off).await;
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(again["result"]["computer"]["enabled"], false, "{again}");
    assert_eq!(held.entries(), 1, "the retry turned the computer off again");
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn a_secret_written_from_a_phone_put_away_mid_hand_over_is_still_handed_over() {
    let (h, room) = Harness::with_computer().await;
    let grant = h.pair().await;
    let mut phone = wire(&h, &grant).await;
    let held = room.hold();
    let write =
        json!({"id":1,"cmd":"secrets.set","params":{"name":"SHOP_KEY","value":"shop-key-one"}});
    held_at(&mut phone, &held, write.clone()).await;
    put_away(&h, phone).await;
    held.release.cancel();
    assert!(
        went_on(&held).await,
        "the secret's hand-over was dropped with the wire: running computers keep the old value"
    );
    let mut back = wire(&h, &grant).await;
    let again = asked(&mut back, write).await;
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(again["result"]["name"], "SHOP_KEY", "{again}");
    assert_eq!(held.entries(), 1, "the retry wrote the secret again");
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn a_passkey_approved_from_a_companion_put_away_mid_answer_is_still_answered() {
    let (h, room) = Harness::with_computer().await;
    let grant = h.pair_companion().await;
    let mut phone = wire(&h, &grant).await;
    let held = room.hold();
    let approve = json!({"id":1,"cmd":"secrets.passkey.answer","params":{"personaId":"ada","askId":"ask-1","approved":true}});
    held_at(&mut phone, &held, approve.clone()).await;
    put_away(&h, phone).await;
    held.release.cancel();
    assert!(
        went_on(&held).await,
        "the passkey answer was dropped with the wire, leaving the request answering for good"
    );
    let mut back = wire(&h, &grant).await;
    let again = asked(&mut back, approve).await;
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(again["result"]["state"], "approved", "{again}");
    assert_eq!(held.entries(), 1, "the retry answered the passkey again");
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn an_owner_phone_moving_remote_to_one_address_finds_it_listening_there_on_its_next_wire() {
    let h = Harness::on_interfaces().await;
    let grant = h.pair().await;
    let mut phone = wire(&h, &grant).await;
    let address = h.remote.status().addresses[0].clone();
    let configure =
        json!({"id":1,"cmd":"remote.configure","params":{"enabled":true,"host":address}});
    // The change closes the very wire that asked for it.
    send(&mut phone, configure.clone()).await;
    sealed_network::closed(&mut phone.socket).await;
    until(
        "Remote was left off: the change was dropped with the wire it closed",
        || {
            let status = h.remote.status();
            status.enabled && status.host == address
        },
    )
    .await;
    let mut back = wire(&h, &grant).await;
    let again = asked(&mut back, configure).await;
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(again["result"]["host"], address.as_str(), "{again}");
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn a_retry_while_the_first_change_is_still_going_waits_for_it_and_nothing_runs_twice() {
    let (h, room) = Harness::with_computer().await;
    let grant = h.pair().await;
    let mut phone = wire(&h, &grant).await;
    let held = room.hold();
    let write =
        json!({"id":1,"cmd":"secrets.set","params":{"name":"SHOP_KEY","value":"shop-key-one"}});
    held_at(&mut phone, &held, write.clone()).await;
    put_away(&h, phone).await;
    // Still held: the retry waits its bound and is told so, running nothing.
    let mut back = wire(&h, &grant).await;
    let waited = tokio::time::timeout(IN_FLIGHT_WAIT + PROMPTLY, asked(&mut back, write.clone()))
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the retry was not answered at its bound; the change was entered {} times",
                held.entries()
            )
        });
    assert_eq!(waited["ok"], false, "{waited}");
    assert_eq!(waited["error"], STILL_CHANGING, "{waited}");
    assert_eq!(held.entries(), 1, "the retry ran the change a second time");
    held.release.cancel();
    until("the first write went on", || held.done() == 1).await;
    let mut asked_again = write.clone();
    asked_again["id"] = json!(2);
    let again = asked(&mut back, asked_again).await;
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(again["result"]["name"], "SHOP_KEY", "{again}");
    assert_eq!(held.entries(), 1, "the retry ran the change a second time");
    // Heard once, the same words again are a new change.
    let mut new = write;
    new["id"] = json!(3);
    assert_eq!(asked(&mut back, new).await["ok"], true);
    assert_eq!(held.entries(), 2);
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn a_read_from_a_phone_put_away_ends_with_its_wire() {
    let (h, room) = Harness::with_computer().await;
    let grant = h.pair().await;
    let mut phone = wire(&h, &grant).await;
    let ada = teammate(&mut phone, "Ada").await;
    let held = room.hold();
    held_at(
        &mut phone,
        &held,
        json!({"id":1,"cmd":"computer.status","params":{"personaId":ada}}),
    )
    .await;
    put_away(&h, phone).await;
    tokio::time::timeout(ANSWER, held.dropped.cancelled())
        .await
        .expect("a read outlived the wire that asked for it");
    held.release.cancel();
    assert_eq!(held.done(), 0);
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn a_phone_with_as_many_changes_going_as_the_desk_keeps_is_refused_one_more_before_it_starts()
{
    let (h, room) = Harness::with_computer().await;
    let grant = h.pair().await;
    let mut phone = wire(&h, &grant).await;
    let held = room.hold();
    // Each teammate's commands are a lane of their own, so these all go at once.
    let approve = |id: usize| json!({"id":id,"cmd":"secrets.passkey.answer","params":{"personaId":format!("mate-{id}"),"askId":"ask","approved":true}});
    for id in 0..TAKEN_MAX {
        send(&mut phone, approve(id)).await;
    }
    until("every change the desk keeps was taken", || {
        held.entries() == TAKEN_MAX
    })
    .await;
    let refused = tokio::time::timeout(PROMPTLY, asked(&mut phone, approve(TAKEN_MAX)))
        .await
        .expect("one more change than the desk keeps was taken and held");
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"], TOO_MANY_CHANGES, "{refused}");
    assert_eq!(held.entries(), TAKEN_MAX);
    held.release.cancel();
    until("every change taken went on", || held.done() == TAKEN_MAX).await;
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn a_change_still_going_long_after_its_wire_closed_is_given_up_at_the_ceiling_and_runs_again_on_retry()
 {
    let (h, room) = Harness::with_computer().await;
    let grant = h.pair().await;
    let mut phone = wire(&h, &grant).await;
    let held = room.hold();
    let approve = json!({"id":1,"cmd":"secrets.passkey.answer","params":{"personaId":"ada","askId":"ask-1","approved":true}});
    held_at(&mut phone, &held, approve.clone()).await;
    let closing = std::time::Instant::now();
    put_away(&h, phone).await;
    tokio::time::timeout(DETACHED_FOR + ANSWER, held.dropped.cancelled())
        .await
        .expect("a change outlived the ceiling on detached work");
    assert!(
        closing.elapsed() >= DETACHED_FOR,
        "the change was dropped with its wire after {:?}, before the ceiling",
        closing.elapsed()
    );
    // Given up, nothing is kept for it: the retry runs it afresh.
    held.release.cancel();
    let mut back = wire(&h, &grant).await;
    let again = asked(&mut back, approve).await;
    assert_eq!(again["ok"], true, "{again}");
    assert_eq!(held.entries(), 2);
    assert_eq!(held.done.load(Ordering::SeqCst), 1);
    h.remote.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn a_change_still_going_after_its_wire_closed_ends_when_its_phone_is_unpaired() {
    let (h, room) = Harness::with_computer().await;
    let grant = h.pair().await;
    let mut phone = wire(&h, &grant).await;
    let held = room.hold();
    let approve = json!({"id":1,"cmd":"secrets.passkey.answer","params":{"personaId":"ada","askId":"ask-1","approved":true}});
    held_at(&mut phone, &held, approve).await;
    put_away(&h, phone).await;
    h.remote.revoke(&grant.id).unwrap();
    tokio::time::timeout(PROMPTLY, held.dropped.cancelled())
        .await
        .expect("a change outlived the revoke of the phone that asked for it");
    held.release.cancel();
    assert_eq!(held.done(), 0);
    h.remote.configure(false, network::ALL).await.unwrap();
}
