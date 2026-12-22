//! Real controls and Noise callbacks, using disposable member lists.
use super::*;
use crate::contract::{DeskTagChange, SpaceRelayOffer};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

fn owner(host: &Linked) -> Phone {
    let device = host
        .remote
        .devices()
        .into_iter()
        .find(|d| d.kind == Some(PairKind::Desktop))
        .unwrap();
    let public = URL_SAFE_NO_PAD.decode(device.public_key.unwrap()).unwrap();
    host.remote.authenticate_v2(&public).unwrap()
}

fn proposal(host: &Linked) -> SpaceRelayOffer {
    let p = owner(host);
    let status = p.desk_tags(None).unwrap().space_relay.unwrap();
    p.desk_tags(Some(&DeskTagChange::OfferRelay {
        previous: status.revision,
        base: status.base.unwrap(),
    }))
    .unwrap()
    .space_relay
    .unwrap()
    .offer
    .unwrap()
}

fn select(a: &Linked, offer: Option<SpaceRelayOffer>) -> Result<(), String> {
    let previous = a.remote.relay_choice().revision;
    a.remote
        .desk_tags(
            Some(&DeskTagChange::ChooseRelay {
                previous,
                route: offer.map(Box::new),
            }),
            None,
        )
        .map(drop)
}

fn standing(b: &Linked) -> Option<String> {
    b.remote.status().relay.and_then(|r| r.url)
}

#[tokio::test]
async fn signed_choice_reaches_a_sealed_phone_and_desk_then_moves_and_clears() {
    let a = desk("ada", "Ada").await;
    let b = desk("bob", "Bob").await;
    let hub = server("cleo", "Cleo").await;
    let second = server("dan", "Dan").await;
    crate::spaces::ensure(&a.log).unwrap();
    a.remote.found_members().unwrap();
    for other in [&b, &hub, &second] {
        linked_by(&a, other).await;
    }
    until("all three peers admitted", || {
        knows_on(&b, &id(&hub), "Cleo") && knows_on(&hub, &id(&second), "Dan")
    })
    .await;
    let first = proposal(&hub);
    let mut forged = first.clone();
    forged.base.push_str("/bad");
    assert!(select(&a, Some(forged)).is_err());
    select(&a, Some(first.clone())).unwrap();
    until("b registers", || standing(&b).is_some()).await;
    let url = standing(&b).unwrap();
    assert!(url.starts_with(&first.base));
    let name = url.strip_prefix(&format!("{}/", first.base)).unwrap();
    let wrong = URL_SAFE_NO_PAD.decode(desk_key(&a)).unwrap();
    assert!(hub.remote.registrar(name, &wrong).is_none());
    let good = URL_SAFE_NO_PAD.decode(desk_key(&b)).unwrap();
    let seat = hub.remote.registrar(name, &good).unwrap();
    assert!(!seat.owns_work());
    assert!(seat.desk_tags(None).is_err());
    let through = |raw: String| client::PairedDesk {
        desk_id: id(&b),
        name: "Bob".into(),
        url: raw,
        desk_key: desk_key(&b),
        public: None,
        relay: None,
        relay_declined: false,
    };
    let window = a.remote.window_client().member_row();
    let before = through(url.clone());
    let mut active = window.open(&before, None).await.unwrap();
    drop(window.open(&through(url.clone()), None).await.unwrap());
    let phone = client::Client::new(Arc::new(MemoryStore::default()));
    let mut invite = b.remote.pairing_v2(DeviceRole::Owner).unwrap().payload;
    invite.url = url.clone();
    invite.public = None;
    let paired = phone.pair(&invite, "Phone").await.unwrap();
    assert_eq!(paired.desk_key, desk_key(&b));
    drop(phone.open(&through(url.clone()), None).await.unwrap());
    let mut bad = through(url.clone());
    bad.desk_key = desk_key(&a);
    assert!(phone.open(&bad, None).await.is_err());
    until("second sees choice", || {
        second.remote.relay_choice().host.as_ref() == Some(&first)
    })
    .await;
    let next = proposal(&second);
    select(&a, Some(next.clone())).unwrap();
    until("b moves", || {
        standing(&b).is_some_and(|r| r.starts_with(&next.base))
    })
    .await;
    let moved = standing(&b).unwrap();
    // A bridge kept a copy of the original pairing. Its existing channel
    // closes and a dial using that saved object follows the new choice.
    use futures_util::StreamExt;
    assert!(active.next().await.is_none());
    drop(window.open(&before, None).await.unwrap());
    drop(window.open(&through(moved.clone()), None).await.unwrap());
    drop(phone.open(&through(moved.clone()), None).await.unwrap());
    until("old registration retired", || {
        seat.cancel.is_cancelled() && !hub.remote.relay.confirmed(name)
    })
    .await;
    assert!(phone.open(&through(url), None).await.is_err());
    select(&a, None).unwrap();
    until("clear received", || {
        standing(&b).is_none() && !second.remote.space_hosting()
    })
    .await;
    assert!(select(&a, Some(first)).is_err());
    assert!(window.open(&before, None).await.is_err());
    assert!(phone.open(&through(moved), None).await.is_err());
    drop(
        window
            .open(&through(b.remote.status().endpoints[0].clone()), None)
            .await
            .unwrap(),
    );
}

#[tokio::test]
async fn classic_relay_visitor_still_connects_after_a_space_relay_is_chosen() {
    let a = desk("ada", "Ada").await;
    let b = desk("bob", "Bob").await;
    let (_classic_root, classic_hub, _) = super::super::super::relay::served().await;
    let space_hub = server("dan", "Dan").await;
    crate::spaces::ensure(&a.log).unwrap();
    a.remote.found_members().unwrap();
    for other in [&b, &space_hub] {
        linked_by(&a, other).await;
    }
    until("all peers admitted", || {
        knows_on(&b, &id(&space_hub), "Dan")
    })
    .await;

    // Configure classic `/relay/<deskId>` on `b` through `classic_hub`.
    let invite = classic_hub.pairing_v2(DeviceRole::Owner).unwrap();
    let paired = client::Client::new(b.store.clone())
        .pair(&invite.payload, "Bob")
        .await
        .unwrap();
    fs::write(
        b.root.path().join("desks.json"),
        serde_json::to_vec(&vec![paired.clone()]).unwrap(),
    )
    .unwrap();
    b.remote
        .relay_through(Some(paired.desk_id.clone()))
        .unwrap();
    until("classic relay ready", || standing(&b).is_some()).await;
    let classic_url = standing(&b).unwrap();
    assert!(classic_url.contains(&format!("/relay/{}", id(&b))));

    // Cut over to a Space Relay hosted on a different server (`space_hub`).
    let offer = proposal(&space_hub);
    select(&a, Some(offer.clone())).unwrap();
    until("space relay ready", || {
        standing(&b).is_some_and(|url| url.starts_with(&offer.base))
    })
    .await;

    // `saved.relay` is retained and classic `/relay/<deskId>` keeps accepting visitors.
    assert_eq!(
        lock(&b.remote.state).saved.relay.as_deref(),
        Some(paired.desk_id.as_str())
    );
    let via_classic = client::PairedDesk {
        desk_id: id(&b),
        name: "Bob".into(),
        url: classic_url.clone(),
        desk_key: desk_key(&b),
        public: None,
        relay: None,
        relay_declined: false,
    };
    let window = a.remote.window_client().member_row();
    let active = window.open(&via_classic, None).await.unwrap();
    drop(active);

    // Space Relay also works concurrently.
    let via_space = client::PairedDesk {
        url: standing(&b).unwrap(),
        ..via_classic.clone()
    };
    drop(window.open(&via_space, None).await.unwrap());

    // Disabling Remote shuts down both registrations cleanly.
    b.remote.configure(false, "all").await.unwrap();
    until("classic registration closed", || {
        !classic_hub.relay.confirmed(&id(&b))
    })
    .await;
    assert!(lock(&b.remote.state).relay.classic_cancel.is_none());
}

#[tokio::test]
async fn a_relay_choice_reaches_every_member_and_each_registers_under_it_without_a_restart() {
    let a = desk("ada", "Ada").await;
    let b = desk("bob", "Bob").await;
    let hub = server("cleo", "Cleo").await;
    crate::spaces::ensure(&a.log).unwrap();
    a.remote.found_members().unwrap();
    for other in [&b, &hub] {
        linked_by(&a, other).await;
    }
    until("both peers admitted", || {
        knows_on(&b, &id(&hub), "Cleo") && knows_on(&hub, &id(&b), "Bob")
    })
    .await;
    assert!(standing(&b).is_none());
    // A choice made on one desk, a higher seq than either other holds, then
    // turned off there: one deadline from the choice to both following the
    // clear, with no restart.
    let first = proposal(&hub);
    let deadline = Deadline::from_now();
    select(&a, Some(first.clone())).unwrap();
    deadline
        .holds("the hub hosts and b registers at the Relay", || {
            hub.remote.space_hosting()
                && standing(&b).is_some_and(|url| url.starts_with(&first.base))
        })
        .await;
    select(&a, None).unwrap();
    deadline
        .holds("the clear reaches both", || {
            standing(&b).is_none() && !hub.remote.space_hosting()
        })
        .await;
}

#[tokio::test]
async fn host_removal_ends_the_choice_even_after_a_stale_merge() {
    let (studio, hub, b) = studio_and_two_servers().await;
    select(&studio, Some(proposal(&hub))).unwrap();
    until("server registers directly", || standing(&b).is_some()).await;
    let stale = records_of(&b);
    let (_, change) = studio.remote.remove_member(&desk_key(&hub), true).unwrap();
    studio.remote.members_changed(&change);
    until("server drops route", || {
        b.remote.member(&desk_key(&hub)).is_none() && standing(&b).is_none()
    })
    .await;
    let change = b.remote.merge_members(stale).unwrap();
    b.remote.members_changed(&change);
    let c = b.remote.relay_choice();
    assert!(c.host.is_none() && c.revision.is_some());
}

#[tokio::test]
async fn a_desktop_can_host_without_enabling_legacy_grants_or_a_new_listener() {
    let a = desk("ada", "Ada").await;
    let b = desk("bob", "Bob").await;
    crate::spaces::ensure(&a.log).unwrap();
    a.remote.found_members().unwrap();
    linked_by(&a, &b).await;
    let base = a.remote.status().endpoints[0].clone();
    a.remote.set_public_url(Some(&base)).unwrap();
    let offer = a.remote.authorize_host(None, &base, None).unwrap();
    select(&a, Some(offer)).unwrap();
    until("desktop relay ready", || standing(&b).is_some()).await;
    let route = standing(&b).unwrap();
    let name = route.strip_prefix(&format!("{base}/")).unwrap();
    let public = URL_SAFE_NO_PAD.decode(desk_key(&b)).unwrap();
    let role = a.remote.registrar(name, &public).unwrap();
    assert!(!role.owns_work());
    assert!(role.desk_tags(None).is_err());
    assert!(!a.remote.relays());
    a.remote.set_public_url(None).unwrap();
    assert!(role.cancel.is_cancelled());
    assert!(!a.remote.forwarding());
    assert!(a.remote.status().enabled);
}

#[tokio::test]
async fn a_cold_start_keeps_the_latest_registration_and_never_undoes_a_clear() {
    let (a, hub, b) = studio_and_two_servers().await;
    let peers = [id(&a), id(&hub)];
    let ids = peers.each_ref().map(String::as_str);
    select(&a, Some(proposal(&hub))).unwrap();
    until("b is on the chosen relay", || standing(&b).is_some()).await;
    let original = standing(&b).unwrap();
    let stale = records_of(&b);
    let b = put_to_sleep(b, &ids).await.wake_server().await;
    until("the server registers on boot", || {
        standing(&b).as_deref() == Some(&original)
    })
    .await;
    select(&a, None).unwrap();
    until("clear reaches b", || {
        b.remote.relay_choice().host.is_none() && standing(&b).is_none()
    })
    .await;
    let b = put_to_sleep(b, &ids).await.wake_server().await;
    let update = b.remote.merge_members(stale).unwrap();
    b.remote.members_changed(&update);
    let state = b.remote.relay_choice();
    assert!(state.revision.is_some() && state.host.is_none() && standing(&b).is_none());
    assert!(b.remote.relay_through(Some(id(&hub))).is_err());
}

#[tokio::test]
async fn archive_restore_is_bound_to_the_reviewed_entry_and_tag() {
    let (_a, hub, _b) = studio_and_two_servers().await;
    let seat = owner(&hub);
    let brief = crate::session::Brief::job(
        crate::contract::ScheduleKind::Schedule,
        Some(crate::session::now_ms() + 300_000),
        None,
        None,
        None,
        "Before the archive",
        false,
    )
    .unwrap();
    let job = hub.room.schedule_create("bob", brief, true).unwrap();
    let mut bob = crate::room::roster(&hub.log)
        .into_iter()
        .find(|p| p.id == "bob")
        .unwrap();
    bob.avatar = Some(crate::contract::Avatar {
        hash: "f".repeat(64),
        by: crate::contract::AvatarBy::Person,
        updated_at: String::new(),
        recipe: None,
        poses: None,
    });
    crate::room::append_persona(&hub.log, &bob).unwrap();
    hub.room.archive("bob").await.unwrap();
    let rows = seat.desk_archive(None, None).await.unwrap();
    assert_eq!(rows[0]["id"], "bob");
    // Its face is still drawn in the list, so its picture is named too.
    assert_eq!(rows[0]["avatar"], json!("f".repeat(64)));
    let when = rows[0]["archivedAt"].as_i64().unwrap();
    assert!(
        seat.desk_archive(Some("bob"), Some(when - 1))
            .await
            .is_err()
    );
    seat.desk_tags(Some(&DeskTagChange::Teammates { enabled: false }))
        .unwrap();
    assert!(seat.desk_archive(Some("bob"), Some(when)).await.is_err());
    seat.desk_tags(Some(&DeskTagChange::Teammates { enabled: true }))
        .unwrap();
    assert_eq!(
        seat.desk_archive(Some("bob"), Some(when)).await.unwrap(),
        json!([])
    );
    assert!(seat.desk_archive(Some("bob"), Some(when)).await.is_err());
    // Restored from afar, its schedules come back paused, not running.
    let restored = hub
        .room
        .schedule_list()
        .into_iter()
        .find(|j| j.id == job.id)
        .unwrap();
    assert_eq!(restored.paused_on_move, Some(true));
}
