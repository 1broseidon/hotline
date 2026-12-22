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
    serve_on(root, store, loopback()).await
}

/// The server over `root` as it would start, its listener on `listener`.
async fn serve_on(
    root: tempfile::TempDir,
    store: Arc<MemoryStore>,
    listener: std::net::TcpListener,
) -> Linked {
    serve_with(root, store, listener, Fake::new(answers("teammate"))).await
}

async fn serve_with(
    root: tempfile::TempDir,
    store: Arc<MemoryStore>,
    listener: std::net::TcpListener,
    model: Arc<Fake>,
) -> Linked {
    let log = Log::open(root.path());
    // No test desk finds the container runtime of the machine it runs on.
    let room = Room::with_agents_and_computers(
        log.clone(),
        Arc::new(DeskKeys),
        model,
        crate::computer::Computer::with_path(root.path().join("no-runtime")),
    );
    let desk = Arc::new(Desk::with_room(log.clone(), room.clone()));
    let listen = listener.local_addr().unwrap();
    let options = ServeOptions {
        listen,
        public_url: format!("https://{listen}"),
        tls_cert: None,
        tls_key: None,
        letsencrypt: None,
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

/// Two desks of one Space the way 0.53.0-beta.3 left them: `maker`'s window
/// operates `other`, their link is confirmed and bound to the Space on both,
/// and neither has a member list.
async fn linked_as_beta3(maker: &Linked, other: &Linked) {
    let space = crate::spaces::stored(&maker.log).unwrap().unwrap();
    if crate::spaces::current(&other.log).is_none() {
        crate::spaces::join(&other.log, &space).unwrap();
    }
    connect(maker, other).await;
    for (here, there, dials) in [(maker, other, true), (other, maker, false)] {
        let key = desk_key(there);
        let record = linked::Record {
            space: Some(linked::SpaceBinding::Bound {
                id: space.id.clone(),
                key: key.clone(),
            }),
            ..link_record(&id(there), dials, Some(key), None)
        };
        linked::save(&here.log, &record).unwrap();
    }
    maker.remote.restore_links();
    other.remote.restore_links();
}

/// The Space members `desk` has tied an older pairing to, sorted.
fn tied(desk: &Linked) -> Vec<String> {
    let mut tied: Vec<String> = lock(&desk.remote.state)
        .saved
        .grants
        .iter()
        .filter_map(|grant| grant.member.clone())
        .collect();
    tied.sort();
    tied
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

/// Well inside the thirty seconds a member channel waits between its own
/// looks at the list (`LIST_EVERY` rosters, two seconds apart): what a desk
/// holds this soon after the change was made was pushed to it, not polled.
const PUSHED_WITHIN: Duration = Duration::from_secs(8);

/// One deadline for a whole test: [`PUSHED_WITHIN`] from the change, taken
/// just before it is made, and every step after must hold by then.
#[derive(Clone, Copy)]
struct Deadline(tokio::time::Instant);

impl Deadline {
    fn from_now() -> Self {
        Self(tokio::time::Instant::now() + PUSHED_WITHIN)
    }

    /// Waits for `holds`, failing once the deadline has passed, and failing
    /// too when it holds only after the deadline (a slow step before it, or
    /// the last sleep, ran past it).
    async fn holds(self, what: &str, mut holds: impl FnMut() -> bool) {
        while !holds() {
            assert!(
                tokio::time::Instant::now() < self.0,
                "not within {PUSHED_WITHIN:?} of the change: {what}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            tokio::time::Instant::now() <= self.0,
            "held only after {PUSHED_WITHIN:?} from the change: {what}"
        );
    }
}

#[tokio::test]
async fn a_desk_one_member_admits_is_in_every_other_members_list_without_waiting_for_a_look() {
    let (studio, powerhouse, beastie) = studio_and_two_servers().await;
    // Each channel between them has sent its list already, so another look
    // at it is a poll away.
    let mini = desk("dan", "Dan").await;
    let key = desk_key(&mini);
    // From the admission to both servers holding it: one deadline.
    let deadline = Deadline::from_now();
    linked_by(&studio, &mini).await;
    deadline
        .holds("both servers hold the desk the studio admitted", || {
            powerhouse.remote.member(&key).is_some() && beastie.remote.member(&key).is_some()
        })
        .await;
    // And each links with it by itself, as the list says.
    let mini_id = id(&mini);
    until("the servers link with the new desk", || {
        knows_on(&powerhouse, &mini_id, "Dan") && knows_on(&beastie, &mini_id, "Dan")
    })
    .await;
    assert_eq!(
        members_of(&mini),
        keys(&[&studio, &powerhouse, &beastie, &mini])
    );
}

/// A desk that went away and has not come back yet.
struct Asleep {
    root: tempfile::TempDir,
    store: Arc<MemoryStore>,
    address: std::net::SocketAddr,
}

impl Asleep {
    fn listener(&self) -> std::net::TcpListener {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_reuseaddr(true).unwrap();
        socket.bind(self.address).unwrap();
        socket.listen(128).unwrap().into_std().unwrap()
    }

    async fn wake(self) -> Linked {
        let listener = self.listener();
        open_on(self.root, self.store, listener).await
    }

    /// [`Self::wake`], for a desk that is a server.
    async fn wake_server(self) -> Linked {
        let listener = self.listener();
        serve_on(self.root, self.store, listener).await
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
    let address: std::net::SocketAddr = remote
        .status()
        .endpoint
        .unwrap()
        .trim_start_matches("https://")
        .parse()
        .unwrap();
    // A server's listener is the one it was started on.
    let host = if remote.served.is_some() {
        address.to_string()
    } else {
        network::ALL.to_string()
    };
    remote.configure(false, &host).await.unwrap();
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
    // The evicted desk can learn its removal and discard local membership
    // before the stale replay below. Capture its original admission now.
    let before_eviction = records_of(&beastie);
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
            .link(
                &link_door(desk),
                &private,
                &beastie_id,
                crate::remote::floor::GENERATION,
            )
            .await;
        // Refused, and handed its own removal (it never heard of it).
        assert!(
            matches!(refused, Err(client::OpenError::Removed(_))),
            "a removed desk's key was let in"
        );
    }

    // The list as it stood before the removal, and the removed desk's own
    // admission, change nothing: a removal always counts.
    for old in [stale.clone(), before_eviction] {
        let change = powerhouse.remote.merge_members(old).unwrap();
        assert!(change.desks.is_empty() && !change.stored, "{change:?}");
        powerhouse.remote.members_changed(&change);
    }
    assert!(powerhouse.remote.member(&beastie_key).is_none());
    assert!(linked::record(&powerhouse.log, &beastie_id).is_none());
    // The two that remain still reach each other.
    assert!(knows_on(&studio, &id(&powerhouse), "Bob"));
}

/// A removal and the admission that answers it can arrive in one merge.
/// The desk's old link, and every Always given under it, ends first; the
/// link under its new admission is made after and stays.
#[tokio::test]
async fn a_desk_removed_and_added_again_in_one_merge_is_linked_again_with_nothing_kept() {
    let (studio, powerhouse, beastie) = studio_and_two_servers().await;
    let (beastie_id, beastie_key) = (id(&beastie), desk_key(&beastie));
    let old = powerhouse.remote.member(&beastie_key).unwrap().admission;
    let cleo = format!("{beastie_id}/cleo");
    crate::session::consent::grant(&powerhouse.log, &cleo, "bob", "hotline").unwrap();
    // Studio tells nobody until both records are signed, so the other
    // server hears them together.
    studio.remote.remove_member(&beastie_key, false).unwrap();
    studio
        .remote
        .admit_member(beastie.remote.member_subject().unwrap())
        .unwrap();
    let change = powerhouse
        .remote
        .merge_members(records_of(&studio))
        .unwrap();
    assert_eq!(change.removed, vec![beastie_key.clone()]);
    assert!(
        change
            .desks
            .iter()
            .any(|desk| desk.subject.key == beastie_key),
        "{change:?}"
    );
    assert!(!change.removed_self);
    powerhouse.remote.members_changed(&change);
    let now = powerhouse.remote.member(&beastie_key).unwrap().admission;
    assert_ne!(now, old);
    until(
        "the server is linked with again under its new admission",
        || {
            linked::record(&powerhouse.log, &beastie_id)
                .is_some_and(|record| record.key.as_ref() == Some(&beastie_key))
                && knows_on(&powerhouse, &beastie_id, "Cleo")
        },
    )
    .await;
    assert!(!crate::session::consent::in_force(
        &powerhouse.log.load(&crate::log::StreamId::Room),
        &cleo,
        "bob",
        "hotline"
    ));
}

/// Studio removes beastie and admits it again, and powerhouse hears both
/// in one merge and acts on it. Answers beastie's admission before and
/// after.
fn removed_and_added_again(
    studio: &Linked,
    powerhouse: &Linked,
    beastie: &Linked,
) -> (String, String) {
    let key = desk_key(beastie);
    let old = powerhouse.remote.member(&key).unwrap().admission;
    studio.remote.remove_member(&key, false).unwrap();
    studio
        .remote
        .admit_member(beastie.remote.member_subject().unwrap())
        .unwrap();
    let change = powerhouse.remote.merge_members(records_of(studio)).unwrap();
    assert_eq!(change.removed, vec![key.clone()]);
    powerhouse.remote.members_changed(&change);
    let now = powerhouse.remote.member(&key).unwrap().admission;
    assert_ne!(now, old);
    (old, now)
}

/// Whether powerhouse holds beastie's link under `admission`, open and
/// showing its teammate, with no Always of the old link left.
fn linked_again_under(powerhouse: &Linked, beastie_id: &str, admission: &str, cleo: &str) -> bool {
    linked::record(&powerhouse.log, beastie_id)
        .is_some_and(|record| record.admission.as_deref() == Some(admission))
        && knows_on(powerhouse, beastie_id, "Cleo")
        && !crate::session::consent::in_force(
            &powerhouse.log.load(&crate::log::StreamId::Room),
            cleo,
            "bob",
            "hotline",
        )
}

/// A link record is bound to the admission it was made under. One from
/// before records carried it holds only for a desk admitted once; after
/// the desk is removed and admitted again, neither the old record nor one
/// with no admission is used, while the old link's end has not finished:
/// the desk's dials are refused, nothing of the old link opens, and once
/// the end goes through the link is made again under the new admission.
#[tokio::test]
async fn a_link_of_an_earlier_admission_is_refused_while_its_end_is_held_up() {
    let (studio, powerhouse, beastie) = studio_and_two_servers().await;
    let beastie_id = id(&beastie);
    let made = linked::record(&powerhouse.log, &beastie_id).unwrap();
    let old = powerhouse
        .remote
        .member(&desk_key(&beastie))
        .unwrap()
        .admission;
    assert_eq!(made.admission.as_deref(), Some(old.as_str()));
    assert!(powerhouse.remote.bound_to_admission(&made));
    let legacy = linked::Record {
        admission: None,
        ..made.clone()
    };
    assert!(powerhouse.remote.bound_to_admission(&legacy));
    let cleo = format!("{beastie_id}/cleo");
    crate::session::consent::grant(&powerhouse.log, &cleo, "bob", "hotline").unwrap();

    // The end of the old link waits at the door.
    let door = powerhouse.room.hold_linked_door().await;
    let (_, now) = removed_and_added_again(&studio, &powerhouse, &beastie);
    let kept = linked::record(&powerhouse.log, &beastie_id).unwrap();
    assert_eq!(kept.admission.as_deref(), Some(old.as_str()));
    for record in [&kept, &legacy] {
        assert!(!powerhouse.remote.bound_to_admission(record));
    }
    let bound = linked::Record {
        admission: Some(now.clone()),
        ..made
    };
    assert!(powerhouse.remote.bound_to_admission(&bound));
    // A refused dial-back drops its address and can wait for a fresh hint.
    // Dial the pinned listener directly each time so every refusal must come
    // from Powerhouse, regardless of which server opened the original link.
    let target = link_door(&powerhouse);
    let (private, _) = beastie.remote.noise_keys().unwrap();
    let client = client::Client::new(beastie.store.clone());
    for _ in 0..3 {
        let result = client
            .link(&target, &private, &beastie_id, beastie.remote.generation())
            .await;
        match result {
            Err(client::OpenError::Revoked) => {}
            Err(error) => panic!("expected a sealed refusal, got {error:?}"),
            Ok(_) => panic!("the old admission let Beastie in"),
        }
        assert!(!powerhouse.room.links().is_open(&beastie_id));
        assert!(!knows_on(&powerhouse, &beastie_id, "Cleo"));
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!knows_on(&powerhouse, &beastie_id, "Cleo"));

    drop(door);
    until("the link is made again under the new admission", || {
        linked_again_under(&powerhouse, &beastie_id, &now, &cleo)
    })
    .await;
}

/// The end of the old link never finished: the desk restarted first. The
/// record left behind is refused at the door and in a dial, ended at
/// once, and the link made again under the new admission, with no Always
/// of the old one. A record an older build made, with no admission, is
/// treated the same, because the list admitted that desk more than once.
#[tokio::test]
async fn a_restart_before_an_old_link_ended_ends_it_and_links_under_the_new_admission() {
    for legacy in [false, true] {
        let (studio, powerhouse, beastie) = studio_and_two_servers().await;
        let (studio_id, beastie_id) = (id(&studio), id(&beastie));
        let cleo = format!("{beastie_id}/cleo");
        crate::session::consent::grant(&powerhouse.log, &cleo, "bob", "hotline").unwrap();
        if legacy {
            linked::update(&powerhouse.log, &beastie_id, |record| {
                record.admission.take().is_some()
            })
            .unwrap();
        }
        // An end held up this long never finishes in this run.
        let cut_short = powerhouse.room.clone();
        let door = cut_short.hold_linked_door().await;
        let (old, now) = removed_and_added_again(&studio, &powerhouse, &beastie);
        let left = linked::record(&powerhouse.log, &beastie_id).unwrap();
        let expected = (!legacy).then_some(old.as_str());
        assert_eq!(left.admission.as_deref(), expected);

        let powerhouse = put_to_sleep(powerhouse, &[&studio_id, &beastie_id])
            .await
            .wake_server()
            .await;
        until("the link is made again under the new admission", || {
            linked_again_under(&powerhouse, &beastie_id, &now, &cleo)
        })
        .await;
        #[expect(
            clippy::mem_forget,
            reason = "the end held up at the old desk's door must never finish, not even as the test's runtime shuts down"
        )]
        std::mem::forget(door);
    }
}

/// The end of the old link reads the room and goes, but one Always of it
/// cannot be ended: that write fails while every other one works. The end
/// says so and keeps the record, so the desk admitted again stays refused
/// under its old admission. After a restart, where the write works, the
/// record is ended with its Always, and the link is made again under the
/// new admission with nothing inherited: a request across it asks afresh.
#[tokio::test]
async fn an_old_link_whose_always_could_not_be_ended_is_kept_and_its_desk_inherits_nothing() {
    let (studio, powerhouse, beastie) = studio_and_two_servers().await;
    let (studio_id, beastie_id) = (id(&studio), id(&beastie));
    let cleo = format!("{beastie_id}/cleo");
    crate::session::consent::grant(&powerhouse.log, &cleo, "bob", "hotline").unwrap();
    // The log refuses an append to a retired id, and only to that id: the
    // fence makes exactly the write of this Always's end fail in this run,
    // while the link record's own end and everything else are written.
    powerhouse
        .log
        .fence_retired(Some(&[format!("collaboration:{cleo}:bob")]));

    let (old, now) = removed_and_added_again(&studio, &powerhouse, &beastie);
    // Ends the old link as the change does, behind the same door, so by
    // the time this answers every end that started has finished.
    let ended = powerhouse.room.unlinked(&beastie_id).await;
    assert!(ended.is_err(), "{ended:?}");
    let kept = linked::record(&powerhouse.log, &beastie_id);
    let room = powerhouse.log.load(&crate::log::StreamId::Room);
    assert!(crate::session::consent::in_force(
        &room, &cleo, "bob", "hotline"
    ));

    let powerhouse = put_to_sleep(powerhouse, &[&studio_id, &beastie_id])
        .await
        .wake_server()
        .await;
    until("the link is made again under the new admission", || {
        linked_again_under(&powerhouse, &beastie_id, &now, &cleo)
    })
    .await;
    let room = powerhouse.log.load(&crate::log::StreamId::Room);
    assert!(!crate::session::consent::standing(&room, &cleo, "bob"));
    // Cleo's next item to Bob is held for a card, as a first one is.
    let powerhouse_id = id(&powerhouse);
    until("beastie sees Bob again", || {
        knows_on(&beastie, &powerhouse_id, "Bob")
    })
    .await;
    sent_across(&beastie.room, "cleo", "Bob", "After the admission").await;
    until("the item is held for the card on powerhouse", || {
        held_from_there(&powerhouse, "bob", "After the admission")
    })
    .await;
    // The record of the old admission was kept until its end could finish.
    assert_eq!(
        kept.and_then(|record| record.admission).as_deref(),
        Some(old.as_str())
    );
}

#[tokio::test]
async fn a_desk_removed_while_it_was_away_learns_of_it_from_the_first_member_it_dials_and_leaves() {
    let (studio, powerhouse, beastie) = studio_and_two_servers().await;
    let (studio_id, p, beastie_id) = (id(&studio), id(&powerhouse), id(&beastie));
    let (studio_key, beastie_key) = (desk_key(&studio), desk_key(&beastie));
    until("the server knows where to dial studio back", || {
        dials_back(&beastie, &studio_id)
    })
    .await;
    // Something of its own history, from before it went away.
    sent_across(&powerhouse.room, "bob", "Cleo", "Before the removal").await;
    until("the item is held on the server", || {
        held_from_there(&beastie, "cleo", "Before the removal")
    })
    .await;
    let asleep = put_to_sleep(beastie, &[&studio_id, &p]).await;

    // Removed while it is away: nobody dials a removed desk, and the list
    // goes only to members, so nothing is sent after it.
    let (_, change) = studio.remote.remove_member(&beastie_key, false).unwrap();
    studio.remote.members_changed(&change);
    until("the removal reached the other server", || {
        powerhouse.remote.member(&beastie_key).is_none()
            && linked::record(&powerhouse.log, &beastie_id).is_none()
    })
    .await;

    // A key the list never held is refused with nothing more: the removals
    // go only to the key they name.
    let stranger = desk("eve", "Eve").await;
    let (private, _) = stranger.remote.noise_keys().unwrap();
    assert_eq!(
        studio.remote.refusal(&stranger_key()),
        sealed::DEVICE_REJECTED
    );
    let refused = client::Client::new(stranger.store.clone())
        .link(
            &link_door(&studio),
            &private,
            &id(&stranger),
            crate::remote::floor::GENERATION,
        )
        .await;
    assert!(matches!(refused, Err(client::OpenError::Revoked)));
    // The removed key is handed its own removal and no other record.
    let told: Value = serde_json::from_slice(&studio.remote.refusal(&beastie_key)).unwrap();
    let handed = told["removed"].as_array().unwrap();
    assert_eq!(handed.len(), 1);
    assert_eq!(
        (&handed[0]["type"], &handed[0]["subject"]["key"]),
        (&json!("remove"), &json!(beastie_key))
    );

    // It comes back still holding the old list, dials a member, is refused
    // with its removal, and leaves on the spot.
    let beastie = asleep.wake_server().await;
    until("the removed server left the Space", || {
        crate::spaces::current(&beastie.log).is_none() && linked::records(&beastie.log).is_empty()
    })
    .await;
    assert!(beastie.remote.members_answer().is_none());
    assert!(beastie.remote.member(&studio_key).is_none());
    // Its teammate and what that teammate was sent are still there.
    assert!(
        crate::room::roster(&beastie.log)
            .iter()
            .any(|teammate| teammate.name == "Cleo")
    );
    assert!(held_from_there(&beastie, "cleo", "Before the removal"));
    // And it dials nobody from then on.
    let dials = lock(&beastie.remote.link_dials).len();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(lock(&beastie.remote.link_dials).len(), dials);
    assert!(beastie.remote.desk_links().unwrap().is_empty());
    // The two that remain still reach each other.
    assert!(knows_on(&studio, &p, "Bob"));
}

/// MUST 13 on the pairing path: the pairing a desk's window made before it
/// linked is the member's once the link admits it, so it ends with the
/// member and is no second key to come back in on.
#[tokio::test]
async fn a_desk_added_by_a_link_has_its_windows_older_pairing_ended_with_its_membership() {
    let studio = desk("ada", "Ada").await;
    let mini = desk("bob", "Bob").await;
    // The mini's window pairs with studio, then its person links the two.
    linked_by(&mini, &studio).await;
    let (studio_id, mini_id, mini_key) = (id(&studio), id(&mini), desk_key(&mini));
    until("the two desktops share a list", || {
        members_of(&studio) == keys(&[&studio, &mini]) && knows_on(&studio, &mini_id, "Bob")
    })
    .await;
    until(
        "studio tied the mini's window pairing to the member",
        || tied(&studio) == [mini_key.clone()],
    )
    .await;
    // The pairing still opens studio while the mini is a member.
    let window = client::Client::new(mini.store.clone());
    let mut open = window.open(&paired(&mini), None).await.unwrap();
    assert!(open.next().await.is_some());

    studio
        .remote
        .space_remove(&mini_id, None, false, false)
        .unwrap();
    // The session under the older key ends, and the key opens nothing.
    let ended = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(Ok(Message::Text(_))) = open.next().await {}
    });
    ended.await.expect("the older pairing's session ended");
    assert!(matches!(
        window.open(&paired(&mini), None).await,
        Err(client::OpenError::Revoked)
    ));
    assert!(studio.remote.devices().is_empty(), "the grant is gone");
    assert_eq!(studio.remote.removed_member_keys(), [mini_key]);
    // The mini hears of its removal at studio's door and leaves.
    until("the mini left the Space", || {
        crate::spaces::current(&mini.log).is_none()
    })
    .await;
    assert!(linked::record(&mini.log, &studio_id).is_none());
}

/// Security review of the diff, B4: two desktops that became members
/// through a third hold an older window pairing with each other, which no
/// conversion and no pairing of theirs ever tied. The link they make by
/// themselves ties it, so removing one ends its window's key on the other.
#[tokio::test]
async fn an_older_pairing_between_two_desks_a_third_converted_ends_with_the_removed_member() {
    let studio = desk("ada", "Ada").await;
    let mini = desk("bob", "Bob").await;
    let laptop = desk("cleo", "Cleo").await;
    crate::spaces::rename(&studio.log, "DFAM").unwrap();
    // The laptop's window has operated the mini since before any list.
    connect(&laptop, &mini).await;
    linked_as_beta3(&studio, &mini).await;
    // Establish one root before starting the second automatic conversion.
    let first = keys(&[&studio, &mini]);
    until("studio and mini share the first list", || {
        members_of(&studio) == first && members_of(&mini) == first
    })
    .await;
    linked_as_beta3(&studio, &laptop).await;
    let (mini_id, laptop_id) = (id(&mini), id(&laptop));
    let (studio_key, laptop_key) = (desk_key(&studio), desk_key(&laptop));
    until("the beta.3 links are up", || {
        knows_on(&studio, &mini_id, "Bob") && knows_on(&studio, &laptop_id, "Cleo")
    })
    .await;
    // Auto-promotion links both pre-list paired desktops into one signed Space on connect.
    until("the mini and the laptop link by themselves", || {
        knows_on(&mini, &laptop_id, "Cleo") && knows_on(&laptop, &mini_id, "Bob")
    })
    .await;
    let mut both = vec![studio_key, laptop_key.clone()];
    both.sort();
    until("the mini tied each window pairing to its member", || {
        tied(&mini) == both
    })
    .await;
    let window = client::Client::new(laptop.store.clone());
    let at_mini = paired(&laptop);
    assert_eq!(at_mini.desk_id, mini_id);
    assert!(window.open(&at_mini, None).await.is_ok());

    // The laptop is stolen: removed as compromised, at studio.
    studio
        .remote
        .space_remove(&laptop_id, None, true, false)
        .unwrap();
    until("the mini heard the removal", || {
        mini.remote.member(&laptop_key).is_none()
    })
    .await;
    assert!(matches!(
        window.open(&at_mini, None).await,
        Err(client::OpenError::Revoked)
    ));
    assert_eq!(mini.remote.devices().len(), 1, "studio's pairing stays");
    // Its desk key opens no link there either.
    let (private, _) = laptop.remote.noise_keys().unwrap();
    let refused = client::Client::new(laptop.store.clone())
        .link(
            &link_door(&mini),
            &private,
            &laptop_id,
            crate::remote::floor::GENERATION,
        )
        .await;
    assert!(matches!(refused, Err(client::OpenError::Removed(_))));
}

/// Q1: Space-wide `comms` governs every member link together; adding a new
/// desk while `comms` is off keeps Space `comms` off instead of turning it on.
#[tokio::test]
async fn space_comms_off_stays_off_when_another_desk_joins() {
    let studio = desk("ada", "Ada").await;
    let mini = desk("bob", "Bob").await;
    crate::spaces::rename(&studio.log, "DFAM").unwrap();
    studio.remote.found_members().unwrap();
    studio.remote.space_set_comms(false).unwrap();
    linked_by(&studio, &mini).await;
    let mini_id = id(&mini);
    until("the mini is a member", || {
        members_of(&mini) == keys(&[&studio, &mini])
    })
    .await;
    assert!(
        !studio.room.space_comms_on(),
        "adding a desk turned Space comms on"
    );
    until("the mini adopts Space comms off", || {
        !mini.room.space_comms_on()
    })
    .await;
    until("studio hears mini has Space comms off", || {
        studio.room.links().theirs(&mini_id) == Some(crate::contract::LinkSide::Off)
    })
    .await;
    let beastie = server("cleo", "Cleo").await;
    linked_by(&studio, &beastie).await;
    let beastie_id = id(&beastie);
    until("studio added the server", || {
        members_of(&beastie) == keys(&[&studio, &mini, &beastie])
    })
    .await;
    assert!(
        !studio.room.space_comms_on(),
        "adding a server turned Space comms on"
    );
    until("the server adopts Space comms off", || {
        !beastie.room.space_comms_on()
            && studio.room.links().theirs(&beastie_id) == Some(crate::contract::LinkSide::Off)
    })
    .await;
    studio.remote.space_set_comms(true).unwrap();
    until("turning Space comms back on restores rosters", || {
        knows_on(&studio, &mini_id, "Bob") && knows_on(&studio, &beastie_id, "Cleo")
    })
    .await;
}

/// Removals handed back by a desk this desk's list does not hold, or that
/// are not removals of this desk's own key, are not looked at.
#[tokio::test]
async fn removals_handed_back_count_only_from_a_member_and_only_about_this_desk() {
    let (studio, powerhouse, beastie) = studio_and_two_servers().await;
    let (p_key, beastie_key) = (desk_key(&powerhouse), desk_key(&beastie));
    let (removal, _) = studio.remote.remove_member(&beastie_key, false).unwrap();
    // From a key that is no member of the server's list: not taken.
    assert!(
        !beastie
            .remote
            .told_removed(&stranger_key(), vec![removal.clone()])
    );
    // A removal of another desk, handed to the first server: not taken.
    assert!(
        !powerhouse
            .remote
            .told_removed(&desk_key(&studio), vec![removal.clone()])
    );
    // Its own removal, from a member: taken, and it leaves.
    assert!(beastie.remote.told_removed(&p_key, vec![removal]));
    until("the server left the Space", || {
        crate::spaces::current(&beastie.log).is_none()
    })
    .await;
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
            Some(crate::remote::floor::GENERATION),
            Some(expected(&outsider, &studio)),
        )
        .await
        .unwrap();
    let (own, _) = outsider.remote.noise_keys().unwrap();
    let (mut channel, _) = client::Client::new(outsider.store.clone())
        .link(
            &paired(&outsider),
            &own,
            &outsider_id,
            crate::remote::floor::GENERATION,
        )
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
            Some(crate::remote::floor::GENERATION),
            Some(expected(&old, &studio)),
        )
        .await
        .unwrap();
    let (own, _) = old.remote.noise_keys().unwrap();
    let (mut channel, _) = client::Client::new(old.store.clone())
        .link(
            &paired(&old),
            &own,
            &old_id,
            crate::remote::floor::GENERATION,
        )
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
        .all(|(desk, _other)| !desk.room.space_comms_on())
    })
    .await;
    let (_, change) = studio.remote.set_space_comms(true).unwrap();
    studio.remote.members_changed(&change);
    until("and on again", || {
        [(&powerhouse, &b), (&beastie, &p)]
            .iter()
            .all(|(desk, _other)| desk.room.space_comms_on())
    })
    .await;
    // On is not an answer to the card: the item is still held.
    assert!(held_from_there(&beastie, "cleo", "Before"));
}

/// The desks `desk` lists to the phone holding `phone`, by desk id, sorted:
/// its answer to `spaces.members` on the seat that key is given.
async fn listed_to_phone(desk: &Linked, phone: &[u8; 32]) -> Vec<String> {
    let mut seat = client::open_as(&link_door(desk), phone).await.unwrap();
    let ask = json!({"id": 1, "cmd": "spaces.members", "params": {}});
    seat.send(Message::text(ask.to_string())).await.unwrap();
    let reply = answered(&mut seat, 1).await.unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    let mut ids: Vec<String> = reply["result"]["desks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|desk| desk["deskId"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

/// The owner's acceptance case, end to end on real channels. A Space linked
/// desk by desk under 0.53.0-beta.3 (the Studio operates and is linked with
/// two servers that know nothing of each other) is brought together by one
/// confirmation at the Studio; from then on a desk or a phone is added once
/// and works with every desk, a compromised desk removed once is gone from
/// every desk, and a desk of another Space is part of none of it.
#[tokio::test]
async fn a_space_linked_desk_by_desk_is_brought_together_once_then_adds_and_removes_for_every_desk()
{
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    let beastie = server("cleo", "Cleo").await;
    let space = crate::spaces::rename(&studio.log, "DFAM").unwrap();
    linked_as_beta3(&studio, &powerhouse).await;
    linked_as_beta3(&studio, &beastie).await;
    // A fourth desk the Studio's window also operates, in a Space of its own.
    let elsewhere = server("dana", "Dana").await;
    crate::spaces::rename(&elsewhere.log, "Elsewhere").unwrap();
    connect(&studio, &elsewhere).await;
    let (p, b, e) = (id(&powerhouse), id(&beastie), id(&elsewhere));
    until("the beta.3 links are up", || {
        knows_on(&studio, &p, "Bob") && knows_on(&studio, &b, "Cleo")
    })
    .await;
    // Pre-list confirmed links backed by owner pairings auto-promote into the Space on connect.
    until("the two servers link with each other by themselves", || {
        knows_on(&powerhouse, &b, "Cleo") && knows_on(&beastie, &p, "Bob")
    })
    .await;
    let three = keys(&[&studio, &powerhouse, &beastie]);
    for desk in [&studio, &powerhouse, &beastie] {
        assert_eq!(members_of(desk), three);
    }
    sent_across(&powerhouse.room, "bob", "Cleo", "Between servers").await;
    until("a teammate on one server reached one on the other", || {
        held_from_there(&beastie, "cleo", "Between servers")
    })
    .await;

    // A phone joins at the Studio's Space QR, once, and its one key opens
    // the two servers it never paired with.
    let qr = studio
        .remote
        .space_phone(space.id.clone(), "local", vec![])
        .unwrap();
    let (phone, phone_public) = sealed::keypair().unwrap();
    let claim = json!({"secret": qr.payload.secret, "name": "Phone"});
    client::claim_as(&qr.payload, &phone, &claim).await.unwrap();
    let phone_key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(phone_public);
    until("both servers heard of the phone", || {
        [&powerhouse, &beastie]
            .iter()
            .all(|desk| desk.remote.member(&phone_key).is_some())
    })
    .await;
    for desk in [&powerhouse, &beastie] {
        // Only the Studio's window ever paired here.
        assert_eq!(desk.remote.devices().len(), 1, "the phone paired here");
        let door = client::door_as(&link_door(desk), &phone).await.unwrap();
        assert!(door.is_empty(), "the phone's key was not seated");
    }
    let mut all = vec![id(&studio), p.clone(), b.clone()];
    all.sort();
    assert_eq!(listed_to_phone(&powerhouse, &phone).await, all);

    // A new server added at the Studio, once, is on every desk and in what
    // the phone is told.
    let cellar = server("eve", "Eve").await;
    linked_by(&studio, &cellar).await;
    let (c, cellar_key) = (id(&cellar), desk_key(&cellar));
    until("the new server is linked with both others", || {
        knows_on(&powerhouse, &c, "Eve")
            && knows_on(&beastie, &c, "Eve")
            && knows_on(&cellar, &p, "Bob")
            && knows_on(&cellar, &b, "Cleo")
    })
    .await;
    let mut four = all.clone();
    four.push(c.clone());
    four.sort();
    assert_eq!(listed_to_phone(&powerhouse, &phone).await, four);
    assert_eq!(listed_to_phone(&cellar, &phone).await, four);
    let stale = records_of(&cellar);

    // It is compromised: removed once, at the Studio, and gone from every
    // desk and from what the phone is told.
    studio.remote.space_remove(&c, None, true, false).unwrap();
    until("the removal reached both servers", || {
        [&studio, &powerhouse, &beastie].iter().all(|desk| {
            desk.remote.member(&cellar_key).is_none() && linked::record(&desk.log, &c).is_none()
        })
    })
    .await;
    assert_eq!(listed_to_phone(&powerhouse, &phone).await, all);
    assert_eq!(listed_to_phone(&beastie, &phone).await, all);
    // Nothing it holds brings it back: not its key, not the list as it had it.
    let (private, _) = cellar.remote.noise_keys().unwrap();
    for desk in [&studio, &powerhouse, &beastie] {
        let refused = client::Client::new(cellar.store.clone())
            .link(
                &link_door(desk),
                &private,
                &c,
                crate::remote::floor::GENERATION,
            )
            .await;
        assert!(matches!(refused, Err(client::OpenError::Removed(_))));
        let change = desk.remote.merge_members(stale.clone()).unwrap();
        assert!(change.desks.is_empty() && !change.stored, "{change:?}");
        assert!(desk.remote.member(&cellar_key).is_none());
    }
    // The phone it could open while it was a member still opens the others.
    let door = client::door_as(&link_door(&beastie), &phone).await.unwrap();
    assert!(door.is_empty(), "the phone lost its seat with the server");

    // The desk of the other Space was part of none of it: no list, no link,
    // no seat for the Space's phone or for a member desk's key, and nothing
    // from a teammate of this Space in its inbox.
    assert!(members_of(&elsewhere).is_none());
    assert!(elsewhere.remote.desk_links().unwrap().is_empty());
    assert_eq!(elsewhere.remote.devices().len(), 1, "the Studio's window");
    let door = client::door_as(&link_door(&elsewhere), &phone)
        .await
        .unwrap();
    assert_eq!(door, sealed::DEVICE_REJECTED);
    let (private, _) = powerhouse.remote.noise_keys().unwrap();
    let refused = client::Client::new(powerhouse.store.clone())
        .link(
            &link_door(&elsewhere),
            &private,
            &p,
            crate::remote::floor::GENERATION,
        )
        .await;
    assert!(refused.is_err(), "a member's key opened a desk outside");
    // The person cannot link the two Spaces either, even operating both.
    let linking = studio.remote.link(&e, expected(&studio, &elsewhere)).await;
    assert!(linking.is_err(), "two Spaces were linked");
    let said = TeammateTools::new(&studio.room, "ada")
        .call(
            "send",
            &json!({"to": ["Dana"], "title": "Across Spaces", "message": "Hello."}),
        )
        .await;
    assert!(
        said.as_ref()
            .map_or(true, |said| !said.contains("delivery")),
        "{said:?}"
    );
    assert_eq!(crate::store::inbox::of(&elsewhere.log, "dana").len(), 0);
    assert!(studio.remote.member(&desk_key(&elsewhere)).is_none());
}

#[cfg(unix)]
mod compute;
mod fixture;
mod home;
mod project;
mod tools;
mod upgrade;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_server_switches_only_on_review_then_joins_over_the_owner_link() {
    let studio = desk("ada", "Ada").await;
    let space = crate::spaces::rename(&studio.log, "Team").unwrap();
    let node = serve_on(
        tempfile::tempdir().unwrap(),
        Arc::new(MemoryStore::default()),
        loopback(),
    )
    .await;
    crate::spaces::bootstrap(&node.log, true, false, "New server").unwrap();
    let starter = crate::spaces::stored(&node.log).unwrap().unwrap();
    connect(&studio, &node).await;
    let mut window = client::Client::new(studio.store.clone())
        .open(&paired(&studio), None)
        .await
        .unwrap();
    for (number, cmd, params) in [
        (1, "client.hello", json!({"capabilities":["threads2"]})),
        (
            2,
            "spaces.releaseStarter",
            json!({"id":space.id,"key":desk_key(&node)}),
        ),
        (
            5,
            "spaces.releaseStarter",
            json!({"id":starter.id,"key":desk_key(&studio)}),
        ),
        (
            3,
            "spaces.releaseStarter",
            json!({"id":starter.id,"key":desk_key(&node)}),
        ),
        (
            4,
            "spaces.releaseStarter",
            json!({"id":starter.id,"key":desk_key(&node)}),
        ),
    ] {
        let frame = json!({"id":number, "cmd":cmd, "params":params});
        window.send(Message::text(frame.to_string())).await.unwrap();
        let reply = answered(&mut window, number).await.unwrap();
        assert_eq!(reply["ok"], number == 1 || number == 3, "{reply}");
        if number == 1 {
            assert!(
                reply["result"]["capabilities"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("serverStarter"))
            );
        }
    }
    assert!(crate::spaces::stored(&node.log).unwrap().is_none());
    studio
        .remote
        .link(&id(&node), expected(&studio, &node))
        .await
        .unwrap();
    until("both desks have the same signed admissions", || {
        let list = keys(&[&studio, &node]);
        members_of(&studio) == list && members_of(&node) == list
    })
    .await;
    assert_eq!(crate::spaces::stored(&node.log).unwrap(), Some(space));
}

#[tokio::test]
async fn chosen_link_and_untyped_legacy_grant_do_not_auto_promote() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    let space = crate::spaces::rename(&studio.log, "DFAM").unwrap();
    crate::spaces::join(&powerhouse.log, &space).unwrap();
    connect(&studio, &powerhouse).await;
    let (s, p) = (id(&studio), id(&powerhouse));

    // A `Chosen` (not `Bound`) link with a saved pairing in `desks.json`
    // must NOT auto-promote.
    for (here, there, dials) in [(&studio, &powerhouse, true), (&powerhouse, &studio, false)] {
        let key = desk_key(there);
        linked::save(
            &here.log,
            &linked::Record {
                space: Some(linked::SpaceBinding::Chosen {
                    id: space.id.clone(),
                }),
                ..link_record(&id(there), dials, Some(key), None)
            },
        )
        .unwrap();
    }
    studio.remote.restore_links();
    powerhouse.remote.restore_links();
    until("the chosen link opens", || {
        studio.room.links().is_open(&p) && powerhouse.room.links().is_open(&s)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(members_of(&studio).is_none());
    assert!(members_of(&powerhouse).is_none());

    // Downgrading the owner grant on Powerhouse to untyped legacy (`kind: None`)
    // on a `Bound` link must also NOT auto-promote.
    for (here, there, dials) in [(&studio, &powerhouse, true), (&powerhouse, &studio, false)] {
        let key = desk_key(there);
        linked::save(
            &here.log,
            &linked::Record {
                space: Some(linked::SpaceBinding::Bound {
                    id: space.id.clone(),
                    key: key.clone(),
                }),
                ..link_record(&id(there), dials, Some(key), None)
            },
        )
        .unwrap();
    }
    for grant in &mut lock(&powerhouse.remote.state).saved.grants {
        if grant.device.role == DeviceRole::Owner {
            grant.device.kind = None;
        }
    }
    studio.room.links().reopen(&p);
    until("the bound link reopens with untyped grant", || {
        studio.room.links().is_open(&p) && powerhouse.room.links().is_open(&s)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(members_of(&studio).is_none());
    assert!(members_of(&powerhouse).is_none());

    // Restoring `PairKind::Desktop` allows auto-promotion with X25519 proof.
    for grant in &mut lock(&powerhouse.remote.state).saved.grants {
        if grant.device.role == DeviceRole::Owner {
            grant.device.kind = Some(PairKind::Desktop);
        }
    }
    studio.room.links().reopen(&p);
    until(
        "typed desktop grant with valid X25519 proof auto-promotes",
        || {
            let both = keys(&[&studio, &powerhouse]);
            members_of(&studio) == both && members_of(&powerhouse) == both
        },
    )
    .await;
}

#[tokio::test]
async fn snapshot_comms_off_past_v1_cap_propagates_to_all_peers_and_survives_reconnect() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    let beastie = server("cleo", "Cleo").await;
    let (s, p, b) = (id(&studio), id(&powerhouse), id(&beastie));
    linked_by(&studio, &powerhouse).await;
    linked_by(&studio, &beastie).await;
    until("all three desks link directly", || {
        knows_on(&powerhouse, &b, "Cleo") && knows_on(&beastie, &p, "Bob")
    })
    .await;
    studio.remote.ensure_snapshot().unwrap();
    let space = crate::spaces::stored(&studio.log).unwrap().unwrap();
    let root = studio.remote.list().unwrap().root().to_string();
    let me = studio.remote.member_subject().unwrap();
    let signer = studio
        .remote
        .list()
        .unwrap()
        .signs_as(&me.key, me.sign_key.as_deref().unwrap_or_default())
        .unwrap();
    // Fill v1 member log to RECORDS_MAX on Studio.
    let mut count = studio.remote.list().unwrap().records().len();
    while count < crate::members::RECORDS_MAX {
        let mut ext = serde_json::Map::new();
        ext.insert("on".into(), json!(true));
        ext.insert("root".into(), root.clone().into());
        ext.insert("signerAdmission".into(), signer.admission.clone().into());
        let rec = studio
            .remote
            .signed(crate::contract::SpaceMemberRecord {
                v: 1,
                space: space.id.clone(),
                record_type: crate::contract::SpaceMemberType::Setting,
                subject: crate::contract::SpaceMemberSubject {
                    id: crate::members::COMMS.into(),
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
        let rec_id = crate::members::record_id(&rec).unwrap();
        studio
            .log
            .append(
                &crate::log::StreamId::Room,
                &json!({"id": format!("{}:{rec_id}", crate::members::KIND), "kind": crate::members::KIND, "record": rec, "ts": 0}),
            )
            .unwrap();
        count += 1;
    }

    // Turning comms off at Studio succeeds via SpaceSnapshot v2 even at RECORDS_MAX
    // and propagates to both servers (B and C).
    let (_, change) = studio.remote.set_space_comms(false).unwrap();
    studio.remote.members_changed(&change);
    until("snapshot comms=false reaches both servers", || {
        !studio.room.space_comms_on()
            && !powerhouse.room.space_comms_on()
            && !beastie.room.space_comms_on()
            && powerhouse
                .remote
                .current_snapshot()
                .is_some_and(|snap| !snap.comms)
            && beastie
                .remote
                .current_snapshot()
                .is_some_and(|snap| !snap.comms)
    })
    .await;

    // Even after B<->C reconnects, comms remains blocked.
    powerhouse.room.links().reopen(&b);
    until("servers reopen their link", || {
        powerhouse.room.links().is_open(&b) && beastie.room.links().is_open(&p)
    })
    .await;
    assert!(!powerhouse.room.space_comms_on());
    assert!(!beastie.room.space_comms_on());
    let err = TeammateTools::new(&powerhouse.room, "bob")
        .call(
            "send",
            &json!({"to": ["Cleo"], "title": "Should stay blocked", "message": "Check them."}),
        )
        .await
        .unwrap_err();
    assert!(
        err.contains("are off on this desk. Nothing was sent."),
        "{err}"
    );
    assert!(!held_from_there(&beastie, "cleo", "Should stay blocked"));
    let _ = s;
}

mod relay_space;
