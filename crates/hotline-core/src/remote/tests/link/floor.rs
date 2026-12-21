//! The version floor on links (task-606): a desk from 0.53 on makes no link
//! with a desk on 0.52 or older, lets none in from one and keeps none up
//! with one. A link it already has with such a desk is kept, with its key
//! and its addresses, shown as needing that desk updated, dialled only on
//! the slow schedule, and up again by itself once that desk says it is 0.53.
//!
//! A desk on 0.52 is stood in for by a desk of this build told to speak as
//! one (`Remote::speak_as`): no generation anywhere, its link door answering
//! a dial empty as 0.52's did, and as a dialler taking any other answer as a
//! refusal, as 0.52's `client::sealed_as` did.
use super::*;
use crate::contract::PairKind;

/// The desk `desk` again over the same root, key and address, speaking as
/// one of `generation` from before its Remote opens: a desk updated, or
/// gone back to an older Hotline.
async fn restart_as(desk: Linked, linked_with: &[&str], generation: u32) -> Linked {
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
    // Its links end before its Remote does: a link still open as Remote
    // turned off would carry the roster that says it can be dialled
    // nowhere, and the desk that heard it would rightly only wait to be
    // dialled from then on (as `sleep_and_wake`).
    for other in linked_with {
        room.links().forget(other);
    }
    remote.configure(false, network::ALL).await.unwrap();
    drop((remote, room));
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_reuseaddr(true).unwrap();
    socket.bind(address).unwrap();
    let listener = socket.listen(128).unwrap().into_std().unwrap();
    let log = Log::open(root.path());
    let room = Room::with_agents(
        log.clone(),
        Arc::new(DeskKeys),
        Fake::new(answers("teammate")),
    );
    let desk = Arc::new(Desk::with_room(log.clone(), room.clone()));
    let remote = Remote::open_on(listener, root.path(), agents(&desk), store.clone()).unwrap();
    remote.speak_as(generation);
    remote.configure(true, network::ALL).await.unwrap();
    remote.restore().await;
    Linked {
        root,
        log,
        room,
        remote,
        store,
    }
}

/// How `desk` shows its link with `other`, and why.
fn shown(desk: &Linked, other: &str) -> Option<(DeskLinkState, Option<String>)> {
    desk.remote
        .desk_links()
        .unwrap()
        .into_iter()
        .find(|link| link.desk_id == other)
        .map(|link| (link.state, link.error))
}

fn outdated(desk: &Linked, other: &str) -> bool {
    shown(desk, other)
        == Some((
            DeskLinkState::Outdated,
            Some("Update that desk first.".to_string()),
        ))
}

/// Waits until `desk`'s own dial has found a desk under the floor, then
/// three seconds more, in which the fast schedule would have dialled again
/// at least once: answers what `desk` dialled after that first finding.
async fn dialled_after_finding_it_outdated(desk: &Linked) -> Vec<&'static str> {
    until("a dial finds the other desk under the floor", || {
        lock(&desk.remote.link_dials).contains(&"outdated")
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let log = lock(&desk.remote.link_dials).clone();
    let first = log.iter().position(|said| *said == "outdated").unwrap();
    log[first + 1..].to_vec()
}

#[tokio::test]
async fn a_053_desk_makes_no_link_over_the_owner_seat_with_an_older_desk_either_way() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    connect(&laptop, &grizzly).await;
    let grizzly_id = grizzly.remote.status_desktop_id();
    let laptop_id = laptop.remote.status_desktop_id();

    // Grizzly is a 0.52 desk: its sealed hello says no generation, and the
    // laptop asks it nothing.
    grizzly.remote.speak_as(52);
    assert_eq!(
        laptop
            .remote
            .link(&grizzly_id, expected(&laptop, &grizzly))
            .await
            .unwrap_err(),
        "Update that desk first."
    );
    // The laptop is a 0.52 desk: its ask says no generation, and grizzly
    // refuses it in words the laptop's person reads about their own desk.
    grizzly.remote.speak_as(crate::remote::floor::GENERATION);
    laptop.remote.speak_as(52);
    assert_eq!(
        laptop
            .remote
            .link(&grizzly_id, expected(&laptop, &grizzly))
            .await
            .unwrap_err(),
        "Update this desk first."
    );
    // Neither made a record.
    assert!(crate::linked::record(&laptop.log, &grizzly_id).is_none());
    assert!(crate::linked::record(&grizzly.log, &laptop_id).is_none());
    // Both on 0.53, the same seat links them.
    laptop.remote.speak_as(crate::remote::floor::GENERATION);
    laptop
        .remote
        .link(&grizzly_id, expected(&laptop, &grizzly))
        .await
        .unwrap();
    until("linked", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
}

/// The desk that was linked with goes back to 0.52. The desk that made the
/// link keeps it, with its key and addresses, says that desk needs an
/// update, dials it no faster than every few minutes, and is linked again as
/// soon as that desk is on 0.53. The older desk, dialling back, is refused
/// in words 0.52 knows, and keeps its link too.
#[tokio::test]
async fn a_link_to_a_desk_gone_back_to_052_is_kept_and_comes_back_by_itself() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    connect(&laptop, &grizzly).await;
    let grizzly_id = grizzly.remote.status_desktop_id();
    let laptop_id = laptop.remote.status_desktop_id();
    laptop
        .remote
        .link(&grizzly_id, expected(&laptop, &grizzly))
        .await
        .unwrap();
    until("linked, and grizzly told where to dial back", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine") && dials_back(&grizzly, &laptop_id)
    })
    .await;
    let made = crate::linked::record(&laptop.log, &grizzly_id).unwrap();
    let kept_back = crate::linked::record(&grizzly.log, &laptop_id).unwrap();

    let grizzly = restart_as(grizzly, &[&laptop_id], 52).await;
    until("the laptop shows grizzly as needing an update", || {
        outdated(&laptop, &grizzly_id)
    })
    .await;
    // Kept as it was: the same key, the same desk to dial.
    let kept = crate::linked::record(&laptop.log, &grizzly_id).unwrap();
    assert_eq!(kept.key, made.key);
    assert!(kept.dials);
    assert!(!laptop.room.links().is_open(&grizzly_id));
    // Grizzly, as 0.52, dials the laptop back and reads its answer as the
    // refusal 0.52 knows: it keeps the link, its key and where to dial.
    until("grizzly is refused in words it knows", || {
        shown(&grizzly, &laptop_id)
            .is_some_and(|(_, error)| error.as_deref() == Some("The desk refused this session."))
    })
    .await;
    let back = crate::linked::record(&grizzly.log, &laptop_id).unwrap();
    assert_eq!(back.key, kept_back.key);
    assert!(back.endpoints.is_some(), "{back:?}");
    assert!(!grizzly.room.links().is_open(&laptop_id));

    // Once its own dial has found it under the floor, the laptop does not
    // dial it again on the fast schedule.
    assert_eq!(
        dialled_after_finding_it_outdated(&laptop).await,
        Vec::<&str>::new()
    );
    assert!(outdated(&laptop, &grizzly_id));

    // Grizzly is updated and comes back on 0.53. The laptop's owner session
    // reaching it is what cuts the slow wait short, as it does for any link.
    let grizzly = restart_as(grizzly, &[&laptop_id], crate::remote::floor::GENERATION).await;
    super::super::backoff::reached(&grizzly_id);
    until("linked again, both ways", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
    assert_eq!(shown(&laptop, &grizzly_id).unwrap().1, None);
}

/// The desk that made the link goes back to 0.52 and dials it as 0.52 did.
/// The 0.53 desk lets the dial in with its generation, which 0.52 reads as
/// a refusal: no channel stands, the old desk keeps its link (it does not
/// take the answer for an unlink), and the 0.53 desk shows it as needing an
/// update, dialling it back where it said only on the slow schedule and
/// never forgetting where that is.
#[tokio::test]
async fn an_older_desk_dialling_a_053_desk_is_refused_in_words_it_knows_and_both_keep_the_link() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    connect(&laptop, &grizzly).await;
    let grizzly_id = grizzly.remote.status_desktop_id();
    let laptop_id = laptop.remote.status_desktop_id();
    laptop
        .remote
        .link(&grizzly_id, expected(&laptop, &grizzly))
        .await
        .unwrap();
    until("linked, and grizzly told where to dial back", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine") && dials_back(&grizzly, &laptop_id)
    })
    .await;
    let addresses = crate::linked::record(&grizzly.log, &laptop_id)
        .unwrap()
        .endpoints;

    let laptop = restart_as(laptop, &[&grizzly_id], 52).await;
    until("the laptop, as 0.52, is refused", || {
        shown(&laptop, &grizzly_id)
            .is_some_and(|(_, error)| error.as_deref() == Some("The desk refused this session."))
    })
    .await;
    until("grizzly shows the laptop as needing an update", || {
        outdated(&grizzly, &laptop_id)
    })
    .await;
    // The old desk did not take it for the link ending.
    assert!(crate::linked::record(&laptop.log, &grizzly_id).is_some());
    // Grizzly keeps the link and where to dial the laptop back.
    let kept = crate::linked::record(&grizzly.log, &laptop_id).unwrap();
    assert_eq!(kept.endpoints, addresses);
    assert!(!grizzly.room.links().is_open(&laptop_id));
    assert_eq!(
        dialled_after_finding_it_outdated(&grizzly).await,
        Vec::<&str>::new()
    );
    assert_eq!(
        crate::linked::record(&grizzly.log, &laptop_id)
            .unwrap()
            .endpoints,
        addresses
    );

    // Updated, the laptop dials as it starts, and the link is up again.
    let laptop = restart_as(laptop, &[&grizzly_id], crate::remote::floor::GENERATION).await;
    until("linked again, both ways", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
}

/// A desk invitation that says no generation is not claimed, and nothing
/// is kept on either desk.
#[tokio::test]
async fn a_desk_invitation_from_an_older_desk_is_not_claimed() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    grizzly.remote.speak_as(52);
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    assert_eq!(invitation.payload.generation, None);
    assert_eq!(
        laptop.remote.link_with(&invitation.link).await.unwrap_err(),
        "Update that desk first."
    );
    assert_eq!(crate::linked::records(&laptop.log).len(), 0);
    assert_eq!(crate::linked::records(&grizzly.log).len(), 0);
    // Its window is still open: a 0.53 desk's claim of it would be taken.
    assert!(grizzly.remote.pairing_open());
}
