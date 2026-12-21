//! Two desks linked by one's invitation (task-606 A.4-A.6): the claim makes
//! a link record on each desk and nothing else, trusting the key the
//! handshake proved; nothing opens until the inviting desk's person says
//! yes to the code both desks show; then either desk keeps it up.
use super::*;
use crate::contract::{LinkInvited, LinkReach, PairKind};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// Grizzly makes a link invitation and the laptop claims it, as Add a desk
/// does. Nothing is confirmed yet.
async fn invited(laptop: &Linked, grizzly: &Linked) -> (SealedPairing, LinkInvited) {
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let claimed = laptop.remote.link_with(&invitation.link).await.unwrap();
    (invitation, claimed)
}

#[tokio::test]
async fn a_pending_invitation_cannot_offer_a_space_joined_after_the_claim() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let (invitation, _) = invited(&laptop, &grizzly).await;
    let work = crate::spaces::rename(&grizzly.log, "Work").unwrap();
    grizzly.remote.confirm(&invitation.id, true, None).unwrap();
    let record = record(&grizzly, &laptop).unwrap();
    assert_eq!(record.space_error(Some(&work)), Some(crate::linked::RELINK));
    assert!(
        crate::linked::choose_space(
            &grizzly.log,
            &record.desk_id,
            &key(&laptop),
            None,
            None,
            &tokio_util::sync::CancellationToken::new()
        )
        .is_err()
    );
    assert!(!crate::linked::confirmed(&grizzly.log, &record.desk_id));
    assert!(crate::spaces::current(&laptop.log).is_none());
}

/// [`invited`], confirmed at grizzly, and up on both desks.
async fn linked(laptop: &Linked, grizzly: &Linked) {
    let (invitation, _) = invited(laptop, grizzly).await;
    grizzly.remote.confirm(&invitation.id, true, None).unwrap();
    until("linked both ways", || {
        knows(laptop, "Lou") && knows(grizzly, "Clementine")
    })
    .await;
}

fn record(desk: &Linked, of: &Linked) -> Option<crate::linked::Record> {
    crate::linked::record(&desk.log, &of.remote.status_desktop_id())
}

fn key(desk: &Linked) -> String {
    URL_SAFE_NO_PAD.encode(desk.remote.noise_keys().unwrap().1)
}

/// A link claim of `invitation` under `private`, as desk `desk_id`.
async fn claim(
    invitation: &SealedPairing,
    private: &[u8; 32],
    desk_id: &str,
    endpoints: Value,
) -> Result<Value, String> {
    let body = json!({
        "secret": invitation.payload.secret,
        "name": "Somebody",
        "purpose": "link",
        "deskId": desk_id,
        "endpoints": endpoints,
    });
    let (reply, _) = client::claim_as(&invitation.payload, private, &body).await?;
    Ok(serde_json::from_slice(&reply).unwrap())
}

fn somewhere() -> Value {
    json!({"url": "https://192.0.2.7:8788"})
}

#[tokio::test]
async fn link_claim_stores_the_proven_key_not_a_named_one() {
    let grizzly = desk("lou", "Lou").await;
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let (private, public) = sealed::keypair().unwrap();
    let (_, named) = sealed::keypair().unwrap();
    // A key named in the claim is no field a claim has.
    let mut body = json!({
        "secret": invitation.payload.secret, "name": "Somebody", "purpose": "link",
        "deskId": "somebody", "endpoints": somewhere(),
    });
    body["key"] = json!(URL_SAFE_NO_PAD.encode(named));
    assert!(
        client::claim_as(&invitation.payload, &private, &body)
            .await
            .is_err()
    );
    assert_eq!(crate::linked::records(&grizzly.log).len(), 0);
    let reply = claim(&invitation, &private, "somebody", somewhere())
        .await
        .unwrap();
    assert_eq!(reply["deskId"], grizzly.remote.status_desktop_id());
    grizzly.remote.confirm(&invitation.id, true, None).unwrap();
    let kept = crate::linked::record(&grizzly.log, "somebody").unwrap();
    assert_eq!(kept.key, Some(URL_SAFE_NO_PAD.encode(public)));
    assert_eq!(kept.unconfirmed, None);
    assert!(!kept.dials, "the inviting desk did not make the link");
}

#[tokio::test]
async fn an_invited_desk_can_leave_after_unlinking_and_join_another_space() {
    let laptop = desk("clementine", "Clementine").await;
    let work = desk("lou", "Lou").await;
    let personal = desk("lou", "Lou").await;
    let first = crate::spaces::rename(&work.log, "Work").unwrap();
    let second = crate::spaces::rename(&personal.log, "Personal").unwrap();
    linked(&laptop, &work).await;
    assert_eq!(crate::spaces::current(&laptop.log).unwrap().id, first.id);
    assert!(crate::spaces::leave(&laptop.log, &first.id).is_err());
    laptop
        .remote
        .unlink(&work.remote.status_desktop_id())
        .await
        .unwrap();
    crate::spaces::leave(&laptop.log, &first.id).unwrap();
    assert!(crate::spaces::stored(&laptop.log).unwrap().is_none());
    linked(&laptop, &personal).await;
    assert_eq!(crate::spaces::current(&laptop.log).unwrap().id, second.id);
    assert!(record(&laptop, &work).is_none());
}

#[tokio::test]
async fn link_by_invitation_gives_no_owner_seat_either_way() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    linked(&laptop, &grizzly).await;
    // Neither desk's key opens the other's device door, nor is either a device there.
    for (from, to) in [(&laptop, &grizzly), (&grizzly, &laptop)] {
        let (private, _) = from.remote.noise_keys().unwrap();
        let there = client::PairedDesk {
            desk_id: to.remote.status_desktop_id(),
            name: "There".into(),
            url: to.remote.status().endpoint.unwrap(),
            desk_key: key(to),
            public: None,
            relay: None,
            relay_declined: false,
        };
        assert_eq!(
            client::door_as(&there, &private).await.unwrap(),
            sealed::DEVICE_REJECTED
        );
        assert!(to.remote.devices().is_empty());
    }
    // Nor is either listed among the desks this computer opens.
    assert!(crate::remote::relay::paired(laptop.root.path()).is_empty());
    assert!(crate::remote::relay::paired(grizzly.root.path()).is_empty());
}

#[tokio::test]
async fn finish_setup_only_claims_the_selected_links_desktop_invitation() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let other = desk("ada", "Ada").await;
    linked(&laptop, &grizzly).await;
    let id = grizzly.remote.status_desktop_id();
    let client = client::Client::new(laptop.store.clone());
    let desktop = |desk: &Linked| {
        desk.remote
            .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
            .unwrap()
    };
    let wrong = desktop(&other);
    assert!(
        client
            .claim_linked_desktop(&laptop.log, &id, &wrong.payload, "Laptop")
            .await
            .is_err()
    );
    assert!(other.remote.pairing_claim(&wrong.id).unwrap().is_none());

    let right = desktop(&grizzly);
    for (role, kind) in [
        (DeviceRole::Relay, Some(PairKind::Desktop)),
        (DeviceRole::Companion, Some(PairKind::Desktop)),
        (DeviceRole::Owner, None),
        (DeviceRole::Owner, Some(PairKind::Desk)),
        (DeviceRole::Owner, Some(PairKind::Phone)),
    ] {
        let mut wrong = right.payload.clone();
        wrong.role = role;
        wrong.kind = kind;
        assert!(
            client
                .claim_linked_desktop(&laptop.log, &id, &wrong, "Laptop")
                .await
                .is_err()
        );
    }
    let got = client
        .claim_linked_desktop(&laptop.log, &id, &right.payload, "Laptop")
        .await
        .unwrap();
    assert!(matches!(got.paired, client::Paired::Desk(desk) if desk.desk_id == id));
    assert!(got.code.is_some());
    assert_eq!(
        got.code,
        grizzly
            .remote
            .pairing_claim(&right.id)
            .unwrap()
            .unwrap()
            .code
    );
    assert!(grizzly.remote.devices().is_empty());
    grizzly.remote.confirm(&right.id, true, None).unwrap();
    assert_eq!(grizzly.remote.devices()[0].role, DeviceRole::Owner);
    assert!(crate::linked::confirmed(&laptop.log, &id));
    assert!(knows(&laptop, "Lou") && knows(&grizzly, "Clementine"));
}

#[tokio::test]
async fn finish_setup_refuses_a_matching_key_that_answers_with_another_desk_id() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let space = crate::spaces::rename(&laptop.log, "Work").unwrap();
    let mut old = link_record("old-id", false, Some(key(&grizzly)), None);
    old.space = Some(crate::linked::SpaceBinding::Bound {
        id: space.id,
        key: key(&grizzly),
    });
    crate::linked::save(&laptop.log, &old).unwrap();
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    let client = client::Client::new(laptop.store.clone());
    assert!(
        client
            .claim_linked_desktop(&laptop.log, &old.desk_id, &invitation.payload, "Laptop")
            .await
            .is_err()
    );
    // Only the sealed reply reveals the id. No code goes back to the window or SSH.
    assert!(
        grizzly
            .remote
            .pairing_claim(&invitation.id)
            .unwrap()
            .is_some()
    );
    assert!(grizzly.remote.devices().is_empty());
}

#[tokio::test]
async fn known_desk_id_with_another_key_is_refused() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    linked(&laptop, &grizzly).await;
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let (other, _) = sealed::keypair().unwrap();
    let reply = claim(
        &invitation,
        &other,
        &laptop.remote.status_desktop_id(),
        somewhere(),
    )
    .await
    .unwrap();
    assert_eq!(reply, json!({"refused": "linked"}));
    assert_eq!(record(&grizzly, &laptop).unwrap().key, Some(key(&laptop)));
    assert_eq!(crate::linked::records(&grizzly.log).len(), 1);
}

#[tokio::test]
async fn known_key_under_another_desk_id_is_refused() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    linked(&laptop, &grizzly).await;
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let (private, _) = laptop.remote.noise_keys().unwrap();
    let reply = claim(&invitation, &private, "another-desk", somewhere())
        .await
        .unwrap();
    assert_eq!(reply, json!({"refused": "linked"}));
    assert!(crate::linked::record(&grizzly.log, "another-desk").is_none());
    // The laptop's own check says the same of a desk it knows by another key.
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    crate::linked::update(&laptop.log, &grizzly.remote.status_desktop_id(), |record| {
        record.key = Some(URL_SAFE_NO_PAD.encode([3u8; 32]));
        true
    })
    .unwrap();
    assert_eq!(
        laptop
            .remote
            .link_with(&invitation.link)
            .await
            .err()
            .as_deref(),
        Some("Unlink that desk first.")
    );
}

#[tokio::test]
async fn same_desk_claiming_again_refreshes_one_record() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    linked(&laptop, &grizzly).await;
    let before = record(&grizzly, &laptop).unwrap();
    // Claimed again, a refresh changes nothing there until the yes, and the
    // link keeps working meanwhile.
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let (private, _) = laptop.remote.noise_keys().unwrap();
    let moved = json!({"url": "https://192.0.2.9:8788"});
    let reply = claim(
        &invitation,
        &private,
        &laptop.remote.status_desktop_id(),
        moved.clone(),
    )
    .await
    .unwrap();
    assert!(reply["deskId"].is_string(), "{reply}");
    assert_eq!(
        record(&grizzly, &laptop).unwrap().endpoints,
        before.endpoints
    );
    assert_eq!(state(&grizzly), Some(DeskLinkState::Connected));
    grizzly.remote.confirm(&invitation.id, true, None).unwrap();
    let after = record(&grizzly, &laptop).unwrap();
    assert_eq!(
        after.endpoints,
        Some(serde_json::from_value::<LinkReach>(moved).unwrap())
    );
    assert_eq!(after.key, before.key);
    assert_eq!(crate::linked::records(&grizzly.log).len(), 1);
    // From the laptop, through the real command, the same: one record each.
    let (invitation, _) = invited(&laptop, &grizzly).await;
    grizzly.remote.confirm(&invitation.id, true, None).unwrap();
    assert_eq!(crate::linked::records(&grizzly.log).len(), 1);
    assert_eq!(crate::linked::records(&laptop.log).len(), 1);
}

#[tokio::test]
async fn self_link_by_invitation_is_refused() {
    let grizzly = desk("lou", "Lou").await;
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    assert_eq!(
        grizzly
            .remote
            .link_with(&invitation.link)
            .await
            .err()
            .as_deref(),
        Some("That invitation is this desk's.")
    );
    // Its own key under another id, or another key under its own id: no answer.
    let (own, _) = grizzly.remote.noise_keys().unwrap();
    assert!(
        claim(&invitation, &own, "another-desk", somewhere())
            .await
            .is_err()
    );
    let (other, _) = sealed::keypair().unwrap();
    assert!(
        claim(
            &invitation,
            &other,
            &grizzly.remote.status_desktop_id(),
            somewhere()
        )
        .await
        .is_err()
    );
    assert_eq!(crate::linked::records(&grizzly.log).len(), 0);
    // The window stays open for the desk it was for.
    assert!(grizzly.remote.pairing_open());
}

/// A link claim of a fresh invitation from `grizzly`, under a key of its
/// own as desk "somebody", saying it can be dialled at `endpoints`, and
/// confirmed: where grizzly keeps that it can be dialled. The link is ended
/// again, so the next claim starts from nothing.
async fn kept_after_yes(grizzly: &Linked, endpoints: Value) -> Option<LinkReach> {
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let (private, _) = sealed::keypair().unwrap();
    let reply = claim(&invitation, &private, "somebody", endpoints.clone())
        .await
        .unwrap();
    assert!(reply["deskId"].is_string(), "{endpoints}: {reply}");
    grizzly.remote.confirm(&invitation.id, true, None).unwrap();
    let kept = crate::linked::record(&grizzly.log, "somebody")
        .unwrap()
        .endpoints;
    crate::linked::Links::forget(&grizzly.room.links(), "somebody");
    crate::linked::remove(&grizzly.log, "somebody").unwrap();
    kept
}

/// An address that is not HTTPS, carries credentials or a query, or is too
/// long is kept as nothing, as a roster's `reach` is; a fourth slot is no
/// claim at all.
#[tokio::test]
async fn endpoints_must_be_https_and_at_most_three() {
    let grizzly = desk("lou", "Lou").await;
    let long = format!("https://{}.example", "a".repeat(520));
    for endpoints in [
        json!({"url": "http://192.0.2.7:8788"}),
        json!({"url": "https://user:pass@192.0.2.7:8788"}),
        json!({"public": "https://desk.example/?token=t"}),
        json!({"relay": "wss://relay.example/relay/somebody"}),
        json!({"url": long}),
    ] {
        assert_eq!(
            kept_after_yes(&grizzly, endpoints.clone()).await,
            None,
            "{endpoints}"
        );
    }
    // A fourth address has nowhere to go.
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let (private, _) = sealed::keypair().unwrap();
    let four = json!({"url": "https://192.0.2.7:8788", "public": "https://desk.example", "relay": "https://relay.example/relay/somebody", "other": "https://192.0.2.8:8788"});
    assert!(
        claim(&invitation, &private, "somebody", four)
            .await
            .is_err()
    );
    assert_eq!(crate::linked::records(&grizzly.log).len(), 0);
    let three = json!({"url": "https://192.0.2.7:8788", "public": "https://desk.example", "relay": "https://relay.example/relay/somebody"});
    assert_eq!(
        kept_after_yes(&grizzly, three.clone()).await,
        Some(serde_json::from_value(three).unwrap())
    );
}

#[tokio::test]
async fn either_side_dials_and_only_the_recorded_key_is_let_in() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    linked(&laptop, &grizzly).await;
    let (laptop_id, grizzly_id) = (
        laptop.remote.status_desktop_id(),
        grizzly.remote.status_desktop_id(),
    );
    let nowhere = LinkReach {
        url: Some("https://127.0.0.1:9".into()),
        public: None,
        relay: None,
    };
    let reach = |desk: &Linked, of: &str, to: Option<LinkReach>| {
        crate::linked::update(&desk.log, of, |record| {
            record.endpoints = to.clone();
            true
        })
        .unwrap();
    };
    // Both desks drop the link's channel and dial afresh, as after a sleep.
    let afresh = || async {
        crate::linked::Links::forget(&laptop.room.links(), &grizzly_id);
        crate::linked::Links::forget(&grizzly.room.links(), &laptop_id);
        until("closed", || {
            !laptop.room.links().is_open(&grizzly_id) && !grizzly.room.links().is_open(&laptop_id)
        })
        .await;
        laptop.remote.dial_link(grizzly_id.clone());
        grizzly.remote.dial_link(laptop_id.clone());
        until("linked again", || {
            knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
        })
        .await;
    };
    // The laptop cannot reach grizzly any more: grizzly dials it back.
    let laptop_reach = record(&laptop, &grizzly).unwrap().endpoints;
    reach(&laptop, &grizzly_id, Some(nowhere.clone()));
    afresh().await;
    // Grizzly cannot reach the laptop: the laptop dials it.
    reach(&laptop, &grizzly_id, laptop_reach);
    reach(&grizzly, &laptop_id, Some(nowhere));
    afresh().await;
    // On either desk, only the other's recorded key opens the link.
    let (stranger, _) = sealed::keypair().unwrap();
    for (to, from_id) in [(&laptop, &grizzly_id), (&grizzly, &laptop_id)] {
        let there = client::PairedDesk {
            desk_id: to.remote.status_desktop_id(),
            name: "There".into(),
            url: to.remote.status().endpoint.unwrap(),
            desk_key: key(to),
            public: None,
            relay: None,
            relay_declined: false,
        };
        assert!(matches!(
            client::Client::new(to.store.clone())
                .link(&there, &stranger, from_id, crate::remote::floor::GENERATION)
                .await,
            Err(client::OpenError::Revoked)
        ));
    }
    assert_eq!(state(&laptop), Some(DeskLinkState::Connected));
}

#[tokio::test]
async fn unconfirmed_link_dials_nothing_and_lists_no_teammates() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let (invitation, claimed) = invited(&laptop, &grizzly).await;
    // Grizzly keeps the laptop's key and nowhere to dial it.
    let waiting = record(&grizzly, &laptop).unwrap();
    assert!(waiting.unconfirmed.is_some());
    assert_eq!(waiting.endpoints, None);
    assert_eq!(waiting.key, Some(key(&laptop)));
    // The laptop's dial is told to wait, and opens nothing on either desk.
    let reached = record(&laptop, &grizzly).unwrap();
    assert!(reached.unconfirmed.is_some());
    let (private, _) = laptop.remote.noise_keys().unwrap();
    let there = client::PairedDesk {
        desk_id: grizzly.remote.status_desktop_id(),
        name: claimed.name.clone(),
        url: grizzly.remote.status().endpoint.unwrap(),
        desk_key: key(&grizzly),
        public: None,
        relay: None,
        relay_declined: false,
    };
    assert!(matches!(
        client::Client::new(laptop.store.clone())
            .link(
                &there,
                &private,
                &laptop.remote.status_desktop_id(),
                crate::remote::floor::GENERATION
            )
            .await,
        Err(client::OpenError::Unconfirmed)
    ));
    for desk in [&laptop, &grizzly] {
        assert!(desk.remote.desk_links().unwrap().is_empty());
        assert!(!desk.room.links().is_open(&claimed.desk_id));
        assert!(
            !desk
                .room
                .links()
                .is_open(&laptop.remote.status_desktop_id())
        );
    }
    // Yes: both list it, with the other's teammates.
    grizzly.remote.confirm(&invitation.id, true, None).unwrap();
    until("linked both ways", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
    assert_eq!(record(&laptop, &grizzly).unwrap().unconfirmed, None);
}

#[tokio::test]
async fn both_desks_show_the_same_code_for_a_link() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let (invitation, claimed) = invited(&laptop, &grizzly).await;
    let shown = grizzly
        .remote
        .pairing_claim(&invitation.id)
        .unwrap()
        .unwrap();
    assert_eq!(shown.code, Some(claimed.code.clone()));
    assert_eq!(shown.kind, PairKind::Desk);
    assert_eq!(claimed.desk_id, grizzly.remote.status_desktop_id());
}

#[tokio::test]
async fn no_to_a_link_deletes_it_on_both_desks() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let (invitation, _) = invited(&laptop, &grizzly).await;
    grizzly.remote.confirm(&invitation.id, false, None).unwrap();
    assert!(record(&grizzly, &laptop).is_none());
    // The laptop's waits out its last chance to be let in, then goes too.
    assert!(record(&laptop, &grizzly).is_some());
    laptop.remote.sweep_unconfirmed(now() + 6 * 60_000 + 1);
    assert!(record(&laptop, &grizzly).is_none());
}

#[tokio::test]
async fn an_unanswered_link_is_deleted_after_five_minutes() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let (invitation, _) = invited(&laptop, &grizzly).await;
    grizzly
        .remote
        .sweep_unconfirmed(now() + 5 * 60_000 - 10_000);
    assert!(record(&grizzly, &laptop).is_some());
    grizzly.remote.sweep_unconfirmed(now() + 5 * 60_000 + 1);
    assert!(record(&grizzly, &laptop).is_none());
    assert!(grizzly.remote.confirm(&invitation.id, true, None).is_err());
}

/// Stands `desk` in on the relay `relay` serves, as "Pair a relay" does.
async fn stand_in(desk: &Linked, relay: &Arc<Remote>) {
    let invitation = relay.pairing_v2(DeviceRole::Owner).unwrap();
    let server = client::Client::new(desk.store.clone())
        .pair(&invitation.payload, "Home")
        .await
        .unwrap();
    fs::write(
        desk.root.path().join("desks.json"),
        serde_json::to_vec(&vec![server.clone()]).unwrap(),
    )
    .unwrap();
    desk.remote.relay_through(Some(server.desk_id)).unwrap();
    until("standing in on the relay", || {
        desk.remote
            .status()
            .relay
            .is_some_and(|relay| relay.url.is_some())
    })
    .await;
}

#[tokio::test]
async fn an_automatic_invitation_uses_its_new_relay_despite_a_stale_owner_pairing() {
    let (_root, relay, _) = super::super::relay::served().await;
    let home = desk("lou", "Lou").await;
    let laptop = desk("clementine", "Clementine").await;
    connect(&laptop, &home).await;
    let owner = paired(&laptop);
    let home_id = home.remote.status_desktop_id();
    unreachable_from(&laptop, &home_id);
    // Home cannot dial back and mask a broken dial from the laptop.
    laptop.remote.configure(false, network::ALL).await.unwrap();
    stand_in(&home, &relay).await;
    let invitation = home
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let mut payload = invitation.payload;
    assert!(payload.relay.is_some());
    assert_eq!(Some(&payload.url), home.remote.status().endpoint.as_ref());
    payload.url = paired(&laptop).url;
    laptop
        .remote
        .link_with(&payload.link().unwrap())
        .await
        .unwrap();
    let target = laptop
        .remote
        .dial_target(&record(&laptop, &home).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(target.url, payload.url);
    assert_eq!(target.relay, payload.relay);
    assert!(paired(&laptop).relay.is_none());
    home.remote.confirm(&invitation.id, true, None).unwrap();
    until("the laptop reaches home through the new relay", || {
        knows(&laptop, "Lou") && knows(&home, "Clementine") && relay.relay.active_visits() == 1
    })
    .await;

    // Later the invitation's relay goes away, but the owner pairing has
    // learned a working address for the same desk.
    laptop.room.links().forget(&home_id);
    home.remote.relay_through(None).unwrap();
    until("the relayed channel closed", || {
        relay.relay.active_visits() == 0
            && !home
                .room
                .links()
                .is_open(&laptop.remote.status_desktop_id())
    })
    .await;
    pairs_with(&laptop, &[owner]);
    laptop.remote.dial_link(home_id);
    until("the laptop can redial at the updated address", || {
        knows(&laptop, "Lou") && knows(&home, "Clementine")
    })
    .await;
}

#[tokio::test]
async fn relay_only_links_require_a_live_visit_from_claim_to_roster() {
    let (_root, relay, _) = super::super::relay::served().await;
    let home = desk("lou", "Lou").await;
    let laptop = desk("clementine", "Clementine").await;
    assert!(home.remote.route_links(None, Some(true)).is_err());
    stand_in(&home, &relay).await;
    let server = home.remote.status().relay.unwrap();
    assert!(!server.links_relay_only);
    let air = crate::remote::found::fake::Air::new();
    home.remote.use_network(air.network());
    let before = home
        .remote
        .desk_invitation_here(Some(DeviceRole::Owner))
        .unwrap();
    let id = before["id"].as_str().unwrap();
    assert!(home.remote.advertising(id));
    home.remote
        .route_links(Some(server.desk_id), Some(true))
        .unwrap();
    assert!(!home.remote.advertising(id));
    // An older caller cannot inadvertently switch the policy off.
    assert!(home.remote.relay_through(None).is_err());
    let invitation = home
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    home.remote.advertise(&invitation.id);
    assert!(!home.remote.advertising(&invitation.id));
    assert_eq!(Some(&invitation.payload.url), server.url.as_ref());
    assert_eq!(invitation.payload.relay, server.url);
    assert!(invitation.payload.public.is_none());
    let reach = home
        .remote
        .link_reach(home.remote.status().endpoint.as_deref());
    assert!(reach.url.is_none() && reach.public.is_none());
    assert_eq!(reach.relay, server.url);

    // Even the correct secret presented to the listener leaves the window unspent.
    let mut direct = invitation.payload.clone();
    direct.url = home.remote.status().endpoint.unwrap();
    direct.relay = None;
    assert!(
        laptop
            .remote
            .link_with(&direct.link().unwrap())
            .await
            .is_err()
    );
    assert!(record(&home, &laptop).is_none());
    let claim = laptop.remote.link_with(&invitation.link).await.unwrap();
    home.remote.confirm(&invitation.id, true, None).unwrap();
    until("only the relay carries the link", || {
        knows(&home, "Clementine") && knows(&laptop, "Lou") && relay.relay.active_visits() == 1
    })
    .await;
    let kept = record(&home, &laptop).unwrap();
    assert!(home.remote.dial_target(&kept).unwrap().is_none());
    assert!(lock(&home.remote.link_dials).is_empty());
    // The policy is not a filter on a phone or desktop owner invitation.
    let owner = home
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    assert_eq!(owner.payload.url, direct.url);
    connect(&laptop, &home).await;
    let mut target = paired(&laptop);
    target.relay = None;
    assert_eq!(target.desk_id, claim.desk_id);
    // Even with a direct owner pairing, every redial uses the invitation.
    let redial = laptop
        .remote
        .dial_target(&record(&laptop, &home).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(Some(redial.url), server.url);
    assert!(redial.public.is_none() && redial.relay.is_none());
    let client = client::Client::new(laptop.store.clone());
    assert!(client.open(&target, None).await.is_ok());
    let (private, _) = laptop.remote.noise_keys().unwrap();
    assert!(matches!(
        client
            .link(
                &target,
                &private,
                &kept.desk_id,
                crate::remote::floor::GENERATION
            )
            .await,
        Err(client::OpenError::Unreachable(_))
    ));
}

#[tokio::test]
async fn relay_only_links_close_a_live_dial_and_stay_closed_without_a_relay_after_restart() {
    let (_root, relay, _) = super::super::relay::served().await;
    let laptop = desk("clementine", "Clementine").await;
    let home = desk("lou", "Lou").await;
    let home_id = home.remote.status_desktop_id();
    let laptop_id = laptop.remote.status_desktop_id();
    linked(&laptop, &home).await;
    stand_in(&laptop, &relay).await;
    let server = laptop.remote.status().relay.unwrap();
    laptop
        .remote
        .route_links(Some(server.desk_id), Some(true))
        .unwrap();
    until("old channel closed", || {
        !laptop.room.links().is_open(&home_id)
    })
    .await;
    assert!(
        laptop
            .remote
            .link(&home_id, expected(&laptop, &home))
            .await
            .is_err_and(|why| why.contains("relay"))
    );
    assert!(
        laptop
            .remote
            .link_with("not an invitation")
            .await
            .is_err_and(|why| why.contains("relay"))
    );
    fs::remove_file(laptop.root.path().join("desks.json")).unwrap();
    let laptop = sleep_and_wake(laptop, &[&home_id]).await;
    let status = laptop.remote.status().relay.unwrap();
    assert!(status.links_relay_only && status.url.is_none());
    assert!(laptop.remote.desk_invitation_here(None).is_err());
    assert!(
        laptop
            .remote
            .dial_target(&record(&laptop, &home).unwrap())
            .unwrap()
            .is_none()
    );
    assert!(
        laptop
            .remote
            .say_goodbye(&record(&laptop, &home).unwrap())
            .await
            .is_err()
    );
    assert!(lock(&laptop.remote.link_dials).is_empty());
    assert!(crate::linked::record(&home.log, &laptop_id).is_some());
    laptop.remote.route_links(None, Some(false)).unwrap();
    until("the kept link can dial directly again", || {
        knows(&laptop, "Lou")
    })
    .await;
}

/// Extends `a_desk_reachable_only_through_its_relay_is_linked_through_it`
/// to a link by invitation: two desks whose own addresses neither can
/// reach link through the relay both stand in on, the claim and every dial
/// cross it, and it keeps nothing of what crosses.
#[tokio::test]
async fn two_desktops_link_through_a_shared_relay() {
    let (relay_root, relay, _) = super::super::relay::served().await;
    let home = desk("lou", "Lou").await;
    let laptop = desk("clementine", "Clementine").await;
    stand_in(&home, &relay).await;
    stand_in(&laptop, &relay).await;
    let before = walkdir(relay_root.path())
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path).unwrap_or_default();
            (path, bytes)
        })
        .collect::<Vec<_>>();

    // Home's own address does not answer from here: the claim goes through the relay.
    let invitation = home
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let mut payload = invitation.payload.clone();
    assert!(payload.relay.is_some());
    payload.url = "https://127.0.0.1:9".into();
    let claimed = laptop
        .remote
        .link_with(&payload.link().unwrap())
        .await
        .unwrap();
    assert_eq!(
        home.remote
            .pairing_claim(&invitation.id)
            .unwrap()
            .unwrap()
            .code,
        Some(claimed.code)
    );
    home.remote.confirm(&invitation.id, true, None).unwrap();

    // Neither reaches the other but through the relay, whichever dials.
    let (home_id, laptop_id) = (
        home.remote.status_desktop_id(),
        laptop.remote.status_desktop_id(),
    );
    let relay_only = |desk: &Linked, of: &str| {
        crate::linked::update(&desk.log, of, |record| {
            let relay = record
                .endpoints
                .as_ref()
                .and_then(|reach| reach.relay.clone());
            assert!(relay.is_some(), "{of} said its relay");
            record.endpoints = Some(LinkReach {
                url: Some("https://127.0.0.1:9".into()),
                public: None,
                relay,
            });
            true
        })
        .unwrap();
    };
    until("home wrote where the laptop is", || {
        record(&home, &laptop).is_some_and(|record| record.endpoints.is_some())
    })
    .await;
    relay_only(&home, &laptop_id);
    relay_only(&laptop, &home_id);
    for (desk, of) in [(&home, &laptop_id), (&laptop, &home_id)] {
        crate::linked::Links::forget(&desk.room.links(), of);
    }
    until("both channels closed", || {
        !home.room.links().is_open(&laptop_id) && !laptop.room.links().is_open(&home_id)
    })
    .await;
    home.remote.dial_link(laptop_id.clone());
    laptop.remote.dial_link(home_id.clone());
    until("linked through the relay", || {
        knows(&laptop, "Lou") && knows(&home, "Clementine")
    })
    .await;
    let said = sent_across(&laptop.room, "clementine", "Lou", "Through the relay").await;
    assert!(said.ends_with("waiting on the person's card"), "{said}");
    assert!(held_from_there(&home, "lou", "Through the relay"));
    for (path, bytes) in walkdir(relay_root.path()).into_iter().map(|path| {
        let bytes = fs::read(&path).unwrap_or_default();
        (path, bytes)
    }) {
        assert!(
            !String::from_utf8_lossy(&bytes).contains("Through the relay"),
            "{path:?}"
        );
        if let Some((_, was)) = before.iter().find(|(old, _)| *old == path) {
            assert_eq!(*was, bytes, "the relay changed {path:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// Shield's review of task-606 (R1-R4): one desk id, one key; where an
// invitation link dials; its pacing; a refused dial back
// ---------------------------------------------------------------------------

/// Writes `desks` as the desks `desk`'s computer is paired with, as the
/// shell keeps them.
fn pairs_with(desk: &Linked, desks: &[client::PairedDesk]) {
    fs::write(
        desk.root.path().join("desks.json"),
        serde_json::to_vec(desks).unwrap(),
    )
    .unwrap();
}

/// `desk`'s own address and key, under the desk id `as_id`: what a desk
/// that answered a pairing with another desk's id would be kept as.
fn paired_as(desk: &Linked, as_id: &str) -> client::PairedDesk {
    client::PairedDesk {
        desk_id: as_id.into(),
        name: "Paired".into(),
        url: desk.remote.status().endpoint.unwrap(),
        desk_key: key(desk),
        public: None,
        relay: None,
        relay_declined: false,
    }
}

/// R1 (a): a desk answering a link invitation with the id of a server this
/// computer is paired with, as a desk or only as a relay, under a key of
/// its own, is refused and nothing is kept; the server itself, under its
/// own key, is not.
#[tokio::test]
async fn a_link_claim_under_a_paired_desks_id_with_another_key_is_refused() {
    let grizzly = desk("lou", "Lou").await;
    let server = desk("ada", "Ada").await;
    connect(&grizzly, &server).await;
    let server_id = server.remote.status_desktop_id();
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let (stranger, _) = sealed::keypair().unwrap();
    assert_eq!(
        claim(&invitation, &stranger, &server_id, somewhere())
            .await
            .unwrap(),
        json!({"refused": "linked"})
    );
    // A relay server's id the same.
    let relay = client::PairedRelay {
        desk_id: "a-relay-server".into(),
        name: "Relay".into(),
        url: "https://192.0.2.9:8788".into(),
        desk_key: URL_SAFE_NO_PAD.encode([5u8; 32]),
        public: None,
    };
    fs::write(
        grizzly.root.path().join("relays.json"),
        serde_json::to_vec(&vec![relay]).unwrap(),
    )
    .unwrap();
    assert_eq!(
        claim(&invitation, &stranger, "a-relay-server", somewhere())
            .await
            .unwrap(),
        json!({"refused": "linked"})
    );
    assert_eq!(crate::linked::records(&grizzly.log).len(), 0);
    assert!(grizzly.remote.pairing_open());
    // The server it is paired with, under the key it is paired under.
    let (own, _) = server.remote.noise_keys().unwrap();
    let reply = claim(&invitation, &own, &server_id, somewhere())
        .await
        .unwrap();
    assert_eq!(reply["deskId"], grizzly.remote.status_desktop_id());
}

/// R1 (b), the other way: an invitation whose desk answers with the id of
/// a desk this computer is paired with under another key is refused, and
/// this desk keeps nothing of it.
#[tokio::test]
async fn an_invitation_answered_with_a_paired_desks_id_under_another_key_is_refused() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let other = desk("ada", "Ada").await;
    let grizzly_id = grizzly.remote.status_desktop_id();
    pairs_with(&laptop, &[paired_as(&other, &grizzly_id)]);
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    assert_eq!(
        laptop
            .remote
            .link_with(&invitation.link)
            .await
            .err()
            .as_deref(),
        Some("Unlink that desk first.")
    );
    assert_eq!(crate::linked::records(&laptop.log).len(), 0);
    assert!(!laptop.room.links().is_open(&grizzly_id));
}

/// R1 (b): a link made by invitation, then a pairing with a desk that
/// answered as the linked desk under its own key. The link is still dialled
/// at its own addresses under its own key, never at that pairing, and
/// comes back up with the desk it was made with.
#[tokio::test]
async fn a_link_never_dials_a_pairing_under_another_key() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let other = desk("ada", "Ada").await;
    linked(&laptop, &grizzly).await;
    let (laptop_id, grizzly_id) = (
        laptop.remote.status_desktop_id(),
        grizzly.remote.status_desktop_id(),
    );
    pairs_with(&laptop, &[paired_as(&other, &grizzly_id)]);
    let kept = record(&laptop, &grizzly).unwrap();
    let target = laptop.remote.dial_target(&kept).unwrap().unwrap();
    assert_eq!(target.desk_key, key(&grizzly));
    assert_ne!(target.url, other.remote.status().endpoint.unwrap());
    // Only the laptop can dial: grizzly is told nowhere it can be reached.
    crate::linked::update(&grizzly.log, &laptop_id, |record| {
        record.endpoints = Some(LinkReach {
            url: Some("https://127.0.0.1:9".into()),
            public: None,
            relay: None,
        });
        true
    })
    .unwrap();
    crate::linked::Links::forget(&laptop.room.links(), &grizzly_id);
    crate::linked::Links::forget(&grizzly.room.links(), &laptop_id);
    until("closed", || {
        !laptop.room.links().is_open(&grizzly_id) && !grizzly.room.links().is_open(&laptop_id)
    })
    .await;
    laptop.remote.dial_link(grizzly_id.clone());
    until("linked again, the laptop's dial", || {
        knows(&laptop, "Lou")
            && knows(&grizzly, "Clementine")
            && laptop.room.links().dialled_here(&grizzly_id) == Some(true)
    })
    .await;
    assert_eq!(record(&laptop, &grizzly).unwrap().key, Some(key(&grizzly)));
    assert_eq!(crate::linked::records(&other.log).len(), 0);
}

/// R2: where a link claim says the claiming desk can be dialled keeps only
/// what a dial back may go to: an address naming no machine, a link-local
/// one, many, or this machine by name (`localhost`) is kept as nothing, in
/// every slot, and the rest of the claim stands. (Loopback by IP is kept
/// only by a desk whose own listener is loopback, as this rig's is, and
/// dropped everywhere else: `reach_naming_loopback_link_local_or_unspecified_is_dropped`
/// holds `client::dial_back_at` to that.)
#[tokio::test]
async fn a_link_claim_naming_loopback_link_local_or_unspecified_keeps_none_of_it() {
    let grizzly = desk("lou", "Lou").await;
    for host in [
        "localhost:8788",
        "LocalHost.:8788",
        "desk.localhost:8788",
        "0.0.0.0:8788",
        "[::]:8788",
        "169.254.10.10:8788",
        "[fe80::1]:8788",
        "[::ffff:169.254.1.1]:8788",
        "224.0.0.251:8788",
        "255.255.255.255:8788",
    ] {
        let address = format!("https://{host}");
        let endpoints = json!({
            "url": address, "public": address, "relay": format!("{address}/relay/somebody"),
        });
        assert_eq!(kept_after_yes(&grizzly, endpoints).await, None, "{address}");
    }
    // Beside an address it keeps, the rest of what it said stands.
    let mixed = json!({
        "url": "https://169.254.10.10:8788",
        "public": "https://desk.example",
        "relay": "https://relay.example/relay/somebody",
    });
    assert_eq!(
        kept_after_yes(&grizzly, mixed).await,
        Some(LinkReach {
            url: None,
            public: Some("https://desk.example".into()),
            relay: Some("https://relay.example/relay/somebody".into()),
        })
    );
}

/// R2: an invitation whose only address names this machine is never
/// dialled, not even to claim it; one that also names an address this desk
/// may dial is claimed and dialled there, and the other is not kept.
#[tokio::test]
async fn an_invitation_naming_loopback_is_never_dialled() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let endpoint = grizzly.remote.status().endpoint.unwrap();
    let port = url::Url::parse(&endpoint).unwrap().port().unwrap();
    // `localhost` reaches grizzly's own listener on this rig: a dial there
    // would be answered.
    let here = format!("https://localhost:{port}");
    let invitation = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let mut payload = invitation.payload.clone();
    payload.url.clone_from(&here);
    assert_eq!(
        (payload.public.as_ref(), payload.relay.as_ref()),
        (None, None)
    );
    assert!(
        laptop
            .remote
            .link_with(&payload.link().unwrap())
            .await
            .is_err()
    );
    assert_eq!(grizzly.remote.pairing_claim(&invitation.id).unwrap(), None);
    assert!(grizzly.remote.pairing_open());
    assert_eq!(crate::linked::records(&laptop.log).len(), 0);
    // Its real address beside it: claimed and kept there alone.
    payload.public = Some(endpoint.clone());
    let claimed = laptop
        .remote
        .link_with(&payload.link().unwrap())
        .await
        .unwrap();
    let kept = record(&laptop, &grizzly).unwrap().endpoints.unwrap();
    assert_eq!(kept.url, None);
    assert_eq!(kept.public, Some(endpoint.clone()));
    let target = laptop
        .remote
        .dial_target(&record(&laptop, &grizzly).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(target.url, endpoint);
    assert_eq!(target.public, None);
    grizzly.remote.confirm(&invitation.id, true, None).unwrap();
    until("linked both ways", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
    assert_eq!(claimed.desk_id, grizzly.remote.status_desktop_id());
}

/// R2: every address an invitation this build makes carries passes the
/// check a claiming desk holds it to: a desktop's own listener, its public
/// address and its relay, and a served desk's address, which is its public
/// one, a path and all (a host name in a real one). Claimed for real, the
/// served desk's is kept whole.
#[tokio::test]
async fn an_invitation_this_build_makes_loses_no_address_to_the_check() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let (_relay_root, relay, _) = super::super::relay::served().await;
    stand_in(&grizzly, &relay).await;
    grizzly
        .remote
        .set_public_url(Some("https://grizzly.example.com"))
        .unwrap();
    let (_served_root, served, served_url) = super::super::relay::served().await;
    let loopback = laptop.remote.loopback_here();
    for (desk, remote) in [("grizzly", &grizzly.remote), ("served", &served)] {
        let invitation = remote
            .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
            .unwrap();
        let said = LinkReach {
            url: Some(invitation.payload.url.clone()),
            public: invitation.payload.public.clone(),
            relay: invitation.payload.relay,
        };
        assert!(said.url.is_some(), "{desk}");
        if desk == "grizzly" {
            assert!(said.public.is_some() && said.relay.is_some(), "{said:?}");
        }
        assert_eq!(
            client::invitation_at(said.clone(), &remote.status_desktop_id(), loopback),
            Some(said),
            "{desk}"
        );
    }
    // A served desk's address has a path: a bare IP it is not.
    assert!(url::Url::parse(&served_url).unwrap().path().len() > 1);
    let named = LinkReach {
        url: Some("https://hotline.example.com/room".into()),
        public: None,
        relay: None,
    };
    assert_eq!(
        client::invitation_at(named.clone(), "served", false),
        Some(named)
    );
    // Claimed through the real command, the served desk's address is kept.
    let invitation = served
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let claimed = laptop.remote.link_with(&invitation.link).await.unwrap();
    let kept = crate::linked::record(&laptop.log, &claimed.desk_id)
        .unwrap()
        .endpoints
        .unwrap();
    assert_eq!(kept.url, Some(served_url.clone()));
    let target = laptop
        .remote
        .dial_target(&crate::linked::record(&laptop.log, &claimed.desk_id).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(target.url, served_url);
}

/// R3: on the desk that made the invitation, which did not make the link
/// and holds where to dial the other, a channel counts on the slow rule
/// (only one that stood long starts the schedule over); on the desk that
/// claimed it, on the usual one.
#[tokio::test]
async fn the_inviting_desk_dials_back_on_the_slow_rule() {
    use crate::remote::backoff::Dialled;
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    linked(&laptop, &grizzly).await;
    let inviting = record(&grizzly, &laptop).unwrap();
    assert!(inviting.endpoints.is_some() && inviting.key.is_some());
    let open_for = std::time::Duration::from_secs(30);
    assert!(matches!(
        crate::remote::link::stood(&inviting, open_for),
        Dialled::StoodBack(_)
    ));
    let claiming = record(&laptop, &grizzly).unwrap();
    assert!(matches!(
        crate::remote::link::stood(&claiming, open_for),
        Dialled::Stood(_)
    ));
}

/// R3: both desks of an invitation link dial it at once, as after a sleep:
/// both desks keep the same one channel.
#[tokio::test]
async fn two_desks_dialling_an_invited_link_at_once_keep_one_channel() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    linked(&laptop, &grizzly).await;
    let (laptop_id, grizzly_id) = (
        laptop.remote.status_desktop_id(),
        grizzly.remote.status_desktop_id(),
    );
    assert!(record(&grizzly, &laptop).unwrap().endpoints.is_some());
    crate::linked::Links::forget(&laptop.room.links(), &grizzly_id);
    crate::linked::Links::forget(&grizzly.room.links(), &laptop_id);
    until("closed", || {
        !laptop.room.links().is_open(&grizzly_id) && !grizzly.room.links().is_open(&laptop_id)
    })
    .await;
    laptop.remote.dial_link(grizzly_id.clone());
    grizzly.remote.dial_link(laptop_id.clone());
    until("connected, one channel the same on both desks", || {
        knows(&laptop, "Lou")
            && knows(&grizzly, "Clementine")
            && matches!(
                (
                    laptop.room.links().dialled_here(&grizzly_id),
                    grizzly.room.links().dialled_here(&laptop_id),
                ),
                (Some(here), Some(there)) if here != there
            )
    })
    .await;
    for desk in [&laptop, &grizzly] {
        assert_eq!(crate::linked::records(&desk.log).len(), 1);
    }
}

/// R4: the desk that made the invitation dials the link back and is
/// refused (the claiming desk ended it unheard): it forgets every address
/// it was told, in this run and on the record, and keeps the link, only
/// waiting from then on, as any desk that dials back does.
#[tokio::test]
async fn a_refused_dial_from_the_inviting_desk_forgets_the_addresses_and_keeps_the_link() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    linked(&laptop, &grizzly).await;
    let (laptop_id, grizzly_id) = (
        laptop.remote.status_desktop_id(),
        grizzly.remote.status_desktop_id(),
    );
    assert!(record(&grizzly, &laptop).unwrap().endpoints.is_some());
    crate::linked::Links::forget(&laptop.room.links(), &grizzly_id);
    crate::linked::Links::forget(&grizzly.room.links(), &laptop_id);
    crate::linked::remove(&laptop.log, &grizzly_id).unwrap();
    until("closed", || {
        !laptop.room.links().is_open(&grizzly_id) && !grizzly.room.links().is_open(&laptop_id)
    })
    .await;
    grizzly.remote.dial_link(laptop_id.clone());
    until("refused, and grizzly forgot where", || {
        grizzly.room.links().endpoints(&laptop_id) == Some(None)
            && record(&grizzly, &laptop).is_some_and(|record| record.endpoints.is_none())
    })
    .await;
    let rows = grizzly.remote.desk_links().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].desk_id, laptop_id);
    assert!(!rows[0].dials, "the waiting side");
    assert_eq!(record(&grizzly, &laptop).unwrap().key, Some(key(&laptop)));
}

/// R4: the desk that claimed the invitation says where it can be dialled
/// in its roster, as any desk that made a link does, judged by the
/// invitation's own address since it has no pairing; the inviting desk,
/// which knew nowhere, dials it there once it cannot be reached itself.
#[tokio::test]
async fn the_inviting_desk_dials_again_once_the_claiming_desk_says_where_it_is() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    linked(&laptop, &grizzly).await;
    let (laptop_id, grizzly_id) = (
        laptop.remote.status_desktop_id(),
        grizzly.remote.status_desktop_id(),
    );
    let afresh = || async {
        crate::linked::Links::forget(&laptop.room.links(), &grizzly_id);
        crate::linked::Links::forget(&grizzly.room.links(), &laptop_id);
        until("closed", || {
            !laptop.room.links().is_open(&grizzly_id) && !grizzly.room.links().is_open(&laptop_id)
        })
        .await;
    };
    // Grizzly knows nowhere to dial the laptop.
    crate::linked::update(&grizzly.log, &laptop_id, |record| {
        record.endpoints.take().is_some()
    })
    .unwrap();
    afresh().await;
    grizzly.remote.dial_link(laptop_id.clone());
    laptop.remote.dial_link(grizzly_id.clone());
    let laptop_at = laptop.remote.status().endpoint.unwrap();
    until("the laptop said where it is", || {
        grizzly
            .room
            .links()
            .endpoints(&laptop_id)
            .flatten()
            .is_some_and(|reach| reach.url.as_deref() == Some(laptop_at.as_str()))
            && record(&grizzly, &laptop).is_some_and(|record| record.endpoints.is_some())
    })
    .await;
    // The laptop cannot reach grizzly any more: grizzly dials it.
    crate::linked::update(&laptop.log, &grizzly_id, |record| {
        record.endpoints = Some(LinkReach {
            url: Some("https://127.0.0.1:9".into()),
            public: None,
            relay: None,
        });
        true
    })
    .unwrap();
    afresh().await;
    grizzly.remote.dial_link(laptop_id.clone());
    laptop.remote.dial_link(grizzly_id.clone());
    until("linked again, grizzly's dial", || {
        knows(&laptop, "Lou")
            && knows(&grizzly, "Clementine")
            && grizzly.room.links().dialled_here(&laptop_id) == Some(true)
    })
    .await;
}

#[tokio::test]
async fn an_invitation_adopts_the_grouped_claimants_space_only_after_confirmation() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let here = crate::spaces::rename(&laptop.log, "Studio").unwrap();
    let (invitation, claimed) = invited(&laptop, &grizzly).await;
    assert!(crate::spaces::current(&grizzly.log).is_none());
    assert!(!crate::linked::confirmed(&laptop.log, &claimed.desk_id));
    grizzly.remote.confirm(&invitation.id, true, None).unwrap();
    until("the invitation agrees on the claimant’s Space", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
    let there = crate::spaces::current(&grizzly.log).unwrap();
    assert_eq!(there.id, here.id);
    assert_eq!(there.name, "Studio");
    assert!(crate::linked::confirmed(&laptop.log, &claimed.desk_id));
}

#[tokio::test]
async fn even_a_confirmed_invitation_cannot_merge_identically_named_spaces() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let here = crate::spaces::ensure(&laptop.log).unwrap();
    let there = crate::spaces::ensure(&grizzly.log).unwrap();
    assert_ne!(there.id, here.id);
    let (invitation, _) = invited(&laptop, &grizzly).await;
    grizzly.remote.confirm(&invitation.id, true, None).unwrap();
    until("both desks explain the different Spaces", || {
        [&laptop, &grizzly].iter().all(|desk| {
            desk.remote
                .desk_links()
                .unwrap()
                .first()
                .is_some_and(|link| {
                    link.error.as_deref() == Some(crate::linked::DIFFERENT_SPACES)
                        && link.teammates.is_empty()
                        && link.state == DeskLinkState::Offline
                })
        })
    })
    .await;
    assert_eq!(crate::spaces::current(&laptop.log).unwrap().id, here.id);
    assert_eq!(crate::spaces::current(&grizzly.log).unwrap().id, there.id);
}
