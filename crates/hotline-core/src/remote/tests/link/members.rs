//! A Space's member list on the real sealed channel: a desk is added once,
//! at a link its person made, and every other desk of the Space links with
//! it by itself; a removal cuts it off everywhere; and the list crosses
//! only a channel between two of its members.
use super::*;
use crate::contract::{SpaceMemberKind, SpaceMemberRecord};
use crate::linked;

/// A served desk with one teammate: a server, by its kind in the list.
async fn server(id: &str, name: &str) -> Linked {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let log = Log::open(root.path());
    let mut teammate = persona(id);
    teammate.name = name.into();
    enrol(&log, &teammate);
    let room = Room::with_agents(
        log.clone(),
        Arc::new(DeskKeys),
        Fake::new(answers("teammate")),
    );
    let desk = Arc::new(Desk::with_room(log.clone(), room.clone()));
    let listener = loopback();
    let listen = listener.local_addr().unwrap();
    let options = ServeOptions {
        listen,
        public_url: format!("https://{listen}"),
        tls_cert: None,
        tls_key: None,
        relay: false,
    };
    let remote = Remote::open_served_on(
        listener,
        root.path(),
        Some(agents(&desk)),
        store.clone(),
        options,
    )
    .unwrap();
    remote.restore().await;
    until("the server listens", || remote.status().enabled).await;
    Linked {
        root,
        log,
        room,
        remote,
        store,
    }
}

/// `maker`'s person connects to `other` and links with it, as the window does.
async fn linked_by(maker: &Linked, other: &Linked) {
    connect(maker, other).await;
    let id = other.remote.status_desktop_id();
    maker
        .remote
        .link(&id, expected(maker, other))
        .await
        .unwrap();
}

fn id(desk: &Linked) -> String {
    desk.remote.status_desktop_id()
}

/// The desks `desk`'s own list holds, by key, or none while it has no list
/// that admits it.
fn members_of(desk: &Linked) -> Option<Vec<String>> {
    let answer = desk.remote.members_answer()?;
    let mut keys: Vec<String> = answer.members.desks.into_iter().map(|d| d.key).collect();
    keys.sort();
    Some(keys)
}

fn keys(desks: &[&Linked]) -> Option<Vec<String>> {
    let mut keys: Vec<String> = desks.iter().map(|desk| desk_key(desk)).collect();
    keys.sort();
    Some(keys)
}

fn records_of(desk: &Linked) -> Vec<SpaceMemberRecord> {
    desk.remote.members_answer().unwrap().records
}

/// Studio, a desktop, with two servers it linked with one at a time.
async fn studio_and_two_servers() -> (Linked, Linked, Linked) {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    let beastie = server("cleo", "Cleo").await;
    linked_by(&studio, &powerhouse).await;
    linked_by(&studio, &beastie).await;
    let (p, b) = (id(&powerhouse), id(&beastie));
    until("the two servers link with each other by themselves", || {
        knows_on(&powerhouse, &b, "Cleo") && knows_on(&beastie, &p, "Bob")
    })
    .await;
    (studio, powerhouse, beastie)
}

#[tokio::test]
async fn two_servers_a_desktop_added_one_at_a_time_link_with_each_other_by_themselves() {
    let (studio, powerhouse, beastie) = studio_and_two_servers().await;
    let all = keys(&[&studio, &powerhouse, &beastie]);
    for desk in [&studio, &powerhouse, &beastie] {
        assert_eq!(members_of(desk), all);
    }
    // Each is in the list as what it is: the kind is the grant.
    let kind = |desk: &Linked| studio.remote.member(&desk_key(desk)).unwrap().kind;
    assert_eq!(kind(&powerhouse), SpaceMemberKind::Server);
    assert_eq!(kind(&studio), SpaceMemberKind::Desktop);
    // Neither server made the link between them, and each holds it bound to
    // the Space under the other's key.
    let record = linked::record(&powerhouse.log, &id(&beastie)).unwrap();
    assert!(!record.dials);
    assert_eq!(record.key, Some(desk_key(&beastie)));
    assert!(linked::confirmed(&beastie.log, &id(&powerhouse)));
    // A teammate on one reaches a teammate on the other, and enters as
    // anyone from another desk does: held for the person's card there.
    sent_across(&powerhouse.room, "bob", "Cleo", "Between servers").await;
    until("the item is held on the other server", || {
        held_from_there(&beastie, "cleo", "Between servers")
    })
    .await;
}

#[tokio::test]
async fn a_desk_asleep_while_another_joined_learns_of_it_from_one_member_and_links_with_it() {
    let studio = desk("ada", "Ada").await;
    let mini = desk("bob", "Bob").await;
    linked_by(&mini, &studio).await;
    let (studio_id, mini_id) = (id(&studio), id(&mini));
    until("the two desktops share a list", || {
        members_of(&mini) == keys(&[&studio, &mini]) && knows_on(&studio, &mini_id, "Bob")
    })
    .await;
    // Studio has heard where the mini is dialled back before it sleeps.
    until("studio knows where the mini is", || {
        dials_back(&studio, &mini_id)
    })
    .await;
    let mini_key = desk_key(&mini);
    let mini = put_to_sleep(mini, &[&studio_id]).await;

    let beastie = server("cleo", "Cleo").await;
    linked_by(&studio, &beastie).await;
    let beastie_id = id(&beastie);
    until("studio added the server", || {
        knows_on(&studio, &beastie_id, "Cleo")
    })
    .await;
    assert!(beastie.remote.member(&mini_key).is_some());

    let mini = mini.wake().await;
    until("the mini and the server link by themselves", || {
        knows_on(&mini, &beastie_id, "Cleo") && knows_on(&beastie, &mini_id, "Bob")
    })
    .await;
    assert_eq!(members_of(&mini), keys(&[&studio, &mini, &beastie]));
}

/// A desk that went away and has not come back yet.
struct Asleep {
    root: tempfile::TempDir,
    store: Arc<MemoryStore>,
    address: std::net::SocketAddr,
}

impl Asleep {
    async fn wake(self) -> Linked {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_reuseaddr(true).unwrap();
        socket.bind(self.address).unwrap();
        let listener = socket.listen(128).unwrap().into_std().unwrap();
        open_on(self.root, self.store, listener).await
    }
}

/// [`sleep_and_wake`], held asleep until the test wakes it.
async fn put_to_sleep(desk: Linked, linked_with: &[&str]) -> Asleep {
    let Linked {
        root,
        store,
        remote,
        room,
        ..
    } = desk;
    let address = remote
        .status()
        .endpoint
        .unwrap()
        .trim_start_matches("https://")
        .parse()
        .unwrap();
    remote.configure(false, network::ALL).await.unwrap();
    for other in linked_with {
        room.links().forget(other);
    }
    drop((remote, room));
    Asleep {
        root,
        store,
        address,
    }
}

#[tokio::test]
async fn a_removed_desk_is_cut_off_on_every_desk_and_no_old_record_brings_it_back() {
    let (studio, powerhouse, beastie) = studio_and_two_servers().await;
    let (beastie_id, beastie_key) = (id(&beastie), desk_key(&beastie));
    let stale = records_of(&powerhouse);
    assert!(powerhouse.remote.member(&beastie_key).is_some());

    let (_, change) = studio.remote.remove_member(&beastie_key, false).unwrap();
    assert_eq!(change.removed, vec![beastie_key.clone()]);
    studio.remote.members_changed(&change);
    // Its channel ends on the desk that removed it before anything else.
    assert!(!studio.room.links().is_open(&beastie_id));
    until("the removal reached the other server", || {
        powerhouse.remote.member(&beastie_key).is_none()
            && linked::record(&powerhouse.log, &beastie_id).is_none()
            && linked::record(&studio.log, &beastie_id).is_none()
    })
    .await;
    assert!(!powerhouse.room.links().is_open(&beastie_id));
    assert_eq!(members_of(&powerhouse), keys(&[&studio, &powerhouse]));

    // Its key opens no link on a desk of the Space any more.
    let (private, _) = beastie.remote.noise_keys().unwrap();
    for desk in [&studio, &powerhouse] {
        let refused = client::Client::new(beastie.store.clone())
            .link(&link_door(desk), &private, &beastie_id, 53)
            .await;
        assert!(
            matches!(refused, Err(client::OpenError::Revoked)),
            "a removed desk's key was let in"
        );
    }

    // The list as it stood before the removal, and the removed desk's own
    // admission, change nothing: a removal always counts.
    for old in [stale.clone(), records_of(&beastie)] {
        let change = powerhouse.remote.merge_members(old).unwrap();
        assert!(change.desks.is_empty() && !change.stored, "{change:?}");
        powerhouse.remote.members_changed(&change);
    }
    assert!(powerhouse.remote.member(&beastie_key).is_none());
    assert!(linked::record(&powerhouse.log, &beastie_id).is_none());
    // The two that remain still reach each other.
    assert!(knows_on(&studio, &id(&powerhouse), "Bob"));
}

#[tokio::test]
async fn a_list_from_a_desk_that_is_not_a_member_or_of_another_space_is_dropped() {
    let studio = desk("ada", "Ada").await;
    let work = desk("dan", "Dan").await;
    let outsider = desk("eve", "Eve").await;
    let space = crate::spaces::ensure(&studio.log).unwrap();
    crate::spaces::rename(&work.log, "Work").unwrap();
    studio.remote.found_members().unwrap();
    work.remote.found_members().unwrap();
    let digest = studio.remote.members_digest().unwrap();
    let foreign = records_of(&work);

    // A record of another Space's list is no record of this one.
    let change = studio.remote.merge_members(foreign.clone()).unwrap();
    assert_eq!((change.dropped, change.stored), (foreign.len(), false));

    // A desk linked with studio the way two desks were before lists, which
    // no list admits, offers studio's own list back and another Space's.
    connect(&outsider, &studio).await;
    crate::spaces::join(&outsider.log, &space).unwrap();
    let outsider_id = id(&outsider);
    studio
        .remote
        .accept_link(
            &outsider_id,
            "Outsider",
            &desk_key(&outsider),
            Some(53),
            Some(expected(&outsider, &studio)),
        )
        .await
        .unwrap();
    let (own, _) = outsider.remote.noise_keys().unwrap();
    let (mut channel, _) = client::Client::new(outsider.store.clone())
        .link(&paired(&outsider), &own, &outsider_id, 53)
        .await
        .unwrap();
    spaces::agree(&mut channel, &outsider.log).await;
    let hello = json!({"id": 1, "cmd": "federation.roster", "params": {
        "teammates": [], "features": linked::FEATURES,
    }});
    channel
        .send(Message::text(hello.to_string()))
        .await
        .unwrap();
    assert_eq!(answered(&mut channel, 1).await.unwrap()["ok"], true);
    for (id, records) in [(2, records_of(&studio)), (3, foreign)] {
        let offer = json!({"id": id, "cmd": "federation.members", "params": {
            "records": records, "reach": {"key": ["https://203.0.113.9:1"]},
        }});
        channel
            .send(Message::text(offer.to_string()))
            .await
            .unwrap();
        // Answered as if taken: the desk is told nothing of why.
        assert_eq!(
            answered(&mut channel, id).await.unwrap(),
            json!({"id": id, "ok": true})
        );
    }
    assert_eq!(studio.room.links().members_dropped_so_far(), 2);
    assert_eq!(studio.remote.members_digest().unwrap(), digest);
    assert_eq!(members_of(&studio), keys(&[&studio]));
    assert!(studio.remote.member(&desk_key(&outsider)).is_none());
}

#[tokio::test]
async fn a_desk_from_before_lists_is_sent_none_and_links_as_it_did() {
    let studio = desk("ada", "Ada").await;
    let old = desk("old", "Old").await;
    let space = crate::spaces::ensure(&studio.log).unwrap();
    studio.remote.found_members().unwrap();
    connect(&old, &studio).await;
    crate::spaces::join(&old.log, &space).unwrap();
    let old_id = id(&old);
    studio
        .remote
        .accept_link(
            &old_id,
            "Old desk",
            &desk_key(&old),
            Some(53),
            Some(expected(&old, &studio)),
        )
        .await
        .unwrap();
    let (own, _) = old.remote.noise_keys().unwrap();
    let (mut channel, _) = client::Client::new(old.store.clone())
        .link(&paired(&old), &own, &old_id, 53)
        .await
        .unwrap();
    // Its prelude says no `members`, and its hello no `members` feature.
    spaces::agree(&mut channel, &old.log).await;
    let hello = json!({"id": 1, "cmd": "federation.roster", "params": {
        "teammates": [{"personaId": "old", "name": "Old", "state": "idle", "workingOn": {"title": ""}}],
        "features": ["asides", "inbox", "comms", "dialback"],
    }});
    channel
        .send(Message::text(hello.to_string()))
        .await
        .unwrap();
    until("studio shows the old desk's teammate", || {
        knows_on(&studio, &old_id, "Old")
    })
    .await;
    // Studio's list moves, and still nothing of it is sent there.
    let late = desk("late", "Late").await;
    let (_, change) = studio
        .remote
        .admit_member(late.remote.member_subject().unwrap())
        .unwrap();
    studio.remote.members_changed(&change);
    let mut commands = Vec::new();
    let listening = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(Ok(Message::Text(text))) = channel.next().await {
            let frame: Value = serde_json::from_str(&text).unwrap();
            if let Some(cmd) = frame["cmd"].as_str() {
                commands.push(cmd.to_string());
            }
        }
    });
    let _ = listening.await;
    assert!(commands.iter().any(|cmd| cmd == "federation.roster"));
    assert!(
        commands
            .iter()
            .all(|cmd| cmd == "federation.roster" || cmd == "ping"),
        "{commands:?}"
    );
    assert!(studio.remote.member(&desk_key(&old)).is_none());
}

#[tokio::test]
async fn a_server_adds_nobody_and_a_record_about_a_desk_that_did_not_pair_puts_it_nowhere() {
    // Two servers linked with each other stay two linked desks.
    let powerhouse = server("bob", "Bob").await;
    let beastie = server("cleo", "Cleo").await;
    linked_by(&powerhouse, &beastie).await;
    let (p, b) = (id(&powerhouse), id(&beastie));
    until("the servers' link carries both rosters", || {
        knows_on(&powerhouse, &b, "Cleo") && knows_on(&beastie, &p, "Bob")
    })
    .await;
    for desk in [&powerhouse, &beastie] {
        assert!(desk.remote.members_digest().is_none());
        assert!(desk.remote.members_answer().is_none());
    }

    // A server that is in a list adds nobody either: a desktop linking with
    // it, and not with a desktop of the Space, is linked and in no list.
    let studio = desk("ada", "Ada").await;
    linked_by(&studio, &powerhouse).await;
    until("studio added the server", || {
        members_of(&powerhouse) == keys(&[&studio, &powerhouse])
    })
    .await;
    let mini = desk("dan", "Dan").await;
    linked_by(&mini, &powerhouse).await;
    until("the mini's link with the server is up", || {
        knows_on(&mini, &p, "Bob")
    })
    .await;
    assert!(mini.remote.members_answer().is_none());
    assert!(studio.remote.member(&desk_key(&mini)).is_none());
    assert_eq!(members_of(&powerhouse), keys(&[&studio, &powerhouse]));

    // Studio signs a desk in that never paired with anyone. Handed that
    // list, the desk is in no Space and no list: joining is its own act.
    let stranger = desk("eve", "Eve").await;
    let (_, change) = studio
        .remote
        .admit_member(stranger.remote.member_subject().unwrap())
        .unwrap();
    assert_eq!(change.desks.len(), 1);
    assert!(stranger.remote.merge_members(records_of(&studio)).is_err());
    assert!(crate::spaces::current(&stranger.log).is_none());
    assert!(stranger.remote.members_digest().is_none());
    assert!(stranger.remote.member(&desk_key(&studio)).is_none());
}

#[tokio::test]
async fn turning_the_spaces_messages_off_shuts_every_member_link_and_answers_no_card() {
    let (studio, powerhouse, beastie) = studio_and_two_servers().await;
    let (p, b) = (id(&powerhouse), id(&beastie));
    sent_across(&powerhouse.room, "bob", "Cleo", "Before").await;
    until("the first item waits for its card", || {
        held_from_there(&beastie, "cleo", "Before")
    })
    .await;
    let (_, change) = studio.remote.set_space_comms(false).unwrap();
    assert!(change.settings);
    studio.remote.members_changed(&change);
    until("every desk's side of every member link is off", || {
        [
            (&powerhouse, &b),
            (&beastie, &p),
            (&studio, &p),
            (&studio, &b),
        ]
        .iter()
        .all(|(desk, other)| linked::record(&desk.log, other).is_some_and(|r| r.paused))
    })
    .await;
    let (_, change) = studio.remote.set_space_comms(true).unwrap();
    studio.remote.members_changed(&change);
    until("and on again", || {
        [(&powerhouse, &b), (&beastie, &p)]
            .iter()
            .all(|(desk, other)| linked::record(&desk.log, other).is_some_and(|r| !r.paused))
    })
    .await;
    // On is not an answer to the card: the item is still held.
    assert!(held_from_there(&beastie, "cleo", "Before"));
}
