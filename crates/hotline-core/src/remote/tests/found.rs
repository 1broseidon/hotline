//! Same-network discovery (task-606, discovery D.1-D.4): a desk invitation
//! the local desk opened is advertised for its two minutes, Add a desk's
//! look finds it, and a claim from a found row is checked by six digits made
//! from both keys and both nonces, typed on the inviting desk, then Done on
//! the claiming one. The network is the shared air of [`Air`]; the desks,
//! their listeners and the sealed claims are real.
use super::link::{Linked, desk, knows};
use super::*;
use crate::contract::{FoundDesk, PairKind};
use crate::remote::found::{
    self, Heard, Subnet, advertised_addresses, fake::Air, handed_back, heard_row,
};
use crate::remote::v2::Claimed;
use crate::test_support::until;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use std::net::IpAddr;
use tokio_util::sync::CancellationToken;

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn key_of(desk: &Linked) -> [u8; 32] {
    desk.remote.noise_keys().unwrap().1
}

/// The laptop (Clementine's) and grizzly (Lou's), both on `air`.
async fn two(air: &Arc<Air>) -> (Linked, Linked) {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    laptop.remote.use_network(air.network());
    grizzly.remote.use_network(air.network());
    (laptop, grizzly)
}

/// A desk invitation made at `desk`'s own window, as `remote.pairing` with
/// kind desk from its own seat: its id and its pasted link.
fn invite_here(desk: &Linked) -> (String, String) {
    let made = desk
        .remote
        .desk_invitation_here(Some(DeviceRole::Owner))
        .unwrap();
    (
        made["id"].as_str().unwrap().to_owned(),
        made["link"].as_str().unwrap().to_owned(),
    )
}

/// What `desk`'s look found once it found something.
async fn found_by(desk: &Linked) -> Vec<FoundDesk> {
    let look = desk
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    assert_eq!(look.desks.len(), 0);
    let mut rows = Vec::new();
    until("a row is found", || {
        rows = desk
            .remote
            .discover(Some(look.id.clone()), false, CancellationToken::new())
            .unwrap()
            .desks;
        !rows.is_empty()
    })
    .await;
    rows
}

/// A found claim by `public` with the nonce `na`, as desk `desk_id`.
fn found_claim(na: &[u8; 32], desk_id: &str) -> Vec<u8> {
    json!({
        "found": b64(na),
        "name": "Somebody",
        "purpose": "link",
        "deskId": desk_id,
    })
    .to_string()
    .into_bytes()
}

fn loopback_peer() -> Option<IpAddr> {
    Some(IpAddr::from([127, 0, 0, 1]))
}

fn record(desk: &Linked, of: &Linked) -> Option<crate::linked::Record> {
    crate::linked::record(&desk.log, &of.remote.status_desktop_id())
}

// D.1 The advertisement

#[tokio::test]
async fn only_a_desk_invitation_opened_at_this_desktop_app_is_advertised() {
    let air = Air::new();
    let grizzly = desk("lou", "Lou").await;
    grizzly.remote.use_network(air.network());
    // The local desk's own window, kind desk: advertised.
    let (id, _) = invite_here(&grizzly);
    assert!(grizzly.remote.advertising(&id));
    assert_eq!(air.advertised().len(), 1);
    // The same invitation from an owner seat on another computer is made by
    // `pairing` alone, as `commands::run` makes it: never advertised.
    let owner = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    assert!(!grizzly.remote.advertising(&owner.id));
    assert!(air.advertised().is_empty(), "the replaced window's ended");
    // A phone's or a desktop's window is never advertised, even if asked.
    for kind in [None, Some(PairKind::Phone), Some(PairKind::Desktop)] {
        let window = grizzly.remote.pairing_as(DeviceRole::Owner, kind).unwrap();
        grizzly.remote.advertise(&window.id);
        assert!(!grizzly.remote.advertising(&window.id), "{kind:?}");
    }
    assert_eq!(air.advertised().len(), 0);
    // A served desk and a relay-only server never advertise, whatever is
    // asked.
    for (agents, relay) in [(true, false), (true, true), (false, true)] {
        let (_root, served, _) = super::relay::served_running(agents, relay).await;
        served.use_network(air.network());
        if let Ok(made) = served.desk_invitation_here(Some(DeviceRole::Owner)) {
            assert!(!served.advertising(made["id"].as_str().unwrap()));
        }
        if relay {
            let window = served.pairing_v2(DeviceRole::Relay).unwrap();
            served.advertise(&window.id);
            assert!(!served.advertising(&window.id));
        }
        assert!(!served.discovers());
    }
    assert_eq!(air.advertised().len(), 0);
    assert_eq!(air.started().len(), 1, "only the one window ever went out");
    assert!(grizzly.remote.discovers());
}

#[tokio::test]
async fn the_advertisement_holds_no_secret_and_only_its_six_fields() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let made = grizzly
        .remote
        .desk_invitation_here(Some(DeviceRole::Owner))
        .unwrap();
    let id = made["id"].as_str().unwrap().to_owned();
    let ad = air.advertised().remove(0);
    let keys: Vec<&str> = ad.txt.iter().map(|(key, _)| *key).collect();
    assert_eq!(keys, ["v", "kind", "name", "key", "c", "gen"]);
    let said = |key: &str| ad.txt.iter().find(|(k, _)| *k == key).unwrap().1.clone();
    assert_eq!(said("v"), "1");
    assert_eq!(said("kind"), "desk");
    assert_eq!(said("key"), b64(&key_of(&grizzly)));
    assert_eq!(said("gen"), grizzly.remote.generation().to_string());
    assert_eq!(said("name"), crate::linked::plain(&desktop_name(), 40));
    assert!(ad.instance.starts_with("Hotline-"));
    assert_eq!(ad.instance.len(), "Hotline-".len() + 8);
    assert!(
        ad.instance["Hotline-".len()..]
            .bytes()
            .all(|c| c.is_ascii_hexdigit())
    );
    // Nothing else of the desk's: not the secret, the desk id, the relay or
    // its public address, nor anything of the link.
    let everything = format!("{} {:?}", ad.instance, ad.txt);
    let secret = made["payload"]["secret"].as_str().unwrap();
    assert!(!everything.contains(secret));
    assert!(!everything.contains(&grizzly.remote.status_desktop_id()));
    assert!(!everything.contains(made["link"].as_str().unwrap()));
    // `c` commits to the nonce the claim's answer reveals, and is not it.
    let na = [7u8; 32];
    let Claimed::Linked(_, Some(answer)) = grizzly
        .remote
        .claim_v2(
            &key_of(&laptop),
            &found_claim(&na, &laptop.remote.status_desktop_id()),
            loopback_peer(),
        )
        .unwrap()
    else {
        panic!("an advertised window takes a found claim");
    };
    let nonce: [u8; 32] = URL_SAFE_NO_PAD
        .decode(answer["nonce"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(said("c"), b64(&found::commitment(&nonce)));
    assert!(!everything.contains(&b64(&nonce)));
    // A new window is a new instance and a new commitment.
    grizzly.remote.cancel_pairing(&id).ok();
    invite_here(&grizzly);
    let again = air.advertised().remove(0);
    assert_ne!(again.instance, ad.instance);
    assert_ne!(again.txt[4], ad.txt[4]);
}

#[tokio::test]
async fn the_advertisement_ends_when_the_window_is_claimed_cancelled_expired_or_remote_stops() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    // Claimed, by a pasted claim.
    let (id, link) = invite_here(&grizzly);
    assert_eq!(air.advertised().len(), 1);
    laptop.remote.link_with(&link).await.unwrap();
    assert!(!grizzly.remote.advertising(&id));
    assert_eq!(air.advertised().len(), 0);
    grizzly.remote.confirm(&id, false, None).unwrap();
    // Claimed, by a found claim.
    let (id, _) = invite_here(&grizzly);
    let claimed = grizzly
        .remote
        .claim_v2(
            &key_of(&laptop),
            &found_claim(&[1; 32], &laptop.remote.status_desktop_id()),
            loopback_peer(),
        )
        .unwrap();
    let Claimed::Linked(undo, _) = claimed else {
        panic!("an advertised window takes a found claim");
    };
    assert_eq!(air.advertised().len(), 0);
    grizzly.remote.sealed_claim(&undo, &[0; 32]);
    grizzly.remote.confirm(&id, false, None).unwrap();
    // Cancelled.
    let (id, _) = invite_here(&grizzly);
    grizzly.remote.cancel_pairing(&id).unwrap();
    assert_eq!(air.advertised().len(), 0);
    // Replaced: one window, one advertisement.
    invite_here(&grizzly);
    let (id, _) = invite_here(&grizzly);
    assert_eq!(air.advertised().len(), 1);
    assert!(grizzly.remote.advertising(&id));
    // Remote stops.
    grizzly.remote.configure(false, network::ALL).await.unwrap();
    assert_eq!(air.advertised().len(), 0);
    grizzly.remote.configure(true, network::ALL).await.unwrap();
    // Expired: two minutes on, with nothing else ending it.
    tokio::time::pause();
    let (id, _) = invite_here(&grizzly);
    assert!(grizzly.remote.advertising(&id));
    tokio::time::sleep(Duration::from_secs(119)).await;
    assert_eq!(air.advertised().len(), 1);
    tokio::time::sleep(Duration::from_secs(2)).await;
    until("the expired window's ended", || air.advertised().is_empty()).await;
}

#[test]
fn only_private_addresses_of_the_listener_are_advertised() {
    let endpoints = |hosts: &[&str]| -> Vec<String> {
        hosts
            .iter()
            .map(|host| network::endpoint(host, 8788))
            .collect()
    };
    let all = [
        "203.0.113.9",
        "192.168.1.5",
        "169.254.3.3",
        "100.64.0.7",
        "10.0.0.4",
        "172.20.1.1",
        "fd12::5",
        "fe80::1",
        "2001:db8::9",
        "127.0.0.1",
    ];
    // Were every one of them on the default route's interface.
    let one: Vec<Subnet> = all
        .iter()
        .map(|ip| Subnet {
            ip: ip.parse().unwrap(),
            prefix: 24,
        })
        .collect();
    let (port, kept) = advertised_addresses(&endpoints(&all), &one, false).unwrap();
    assert_eq!(port, 8788);
    let kept: Vec<String> = kept.iter().map(ToString::to_string).collect();
    assert_eq!(kept, ["10.0.0.4", "172.20.1.1", "192.168.1.5", "fd12::5"]);
    // None private: no advertisement.
    assert_eq!(
        advertised_addresses(
            &endpoints(&["203.0.113.9", "100.64.0.7", "169.254.3.3", "127.0.0.1"]),
            &one,
            false
        ),
        None
    );
    assert_eq!(advertised_addresses(&[], &one, false), None);
    // Loopback only on a test rig's own loopback listener.
    assert!(advertised_addresses(&endpoints(&["127.0.0.1"]), &one, true).is_some());
    // No network at all: nothing, even there.
    assert_eq!(
        advertised_addresses(&endpoints(&["127.0.0.1", "192.168.1.5"]), &[], true),
        None
    );
}

#[tokio::test]
async fn after_two_unconfirmed_found_claims_invitations_are_paste_only_for_ten_minutes() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let me = laptop.remote.status_desktop_id();
    let claim_and = |answer: Option<&'static str>| {
        let (id, _) = invite_here(&grizzly);
        assert!(grizzly.remote.advertising(&id));
        let claimed = grizzly
            .remote
            .claim_v2(
                &key_of(&laptop),
                &found_claim(&[3; 32], &me),
                loopback_peer(),
            )
            .unwrap();
        let Claimed::Linked(undo, _) = claimed else {
            panic!("taken");
        };
        grizzly.remote.sealed_claim(&undo, &[0; 32]);
        match answer {
            None => grizzly.remote.confirm(&id, false, None).unwrap(),
            Some(code) => {
                let _ = grizzly.remote.confirm(&id, true, Some(code));
            }
        }
    };
    // One honest typo costs nothing.
    claim_and(Some("000000"));
    let (id, _) = invite_here(&grizzly);
    assert!(grizzly.remote.advertising(&id));
    grizzly.remote.cancel_pairing(&id).unwrap();
    // A typo then a yes: counted from the start again.
    let (id, _) = invite_here(&grizzly);
    let Claimed::Linked(undo, Some(answer)) = grizzly
        .remote
        .claim_v2(
            &key_of(&laptop),
            &found_claim(&[4; 32], &me),
            loopback_peer(),
        )
        .unwrap()
    else {
        panic!("taken");
    };
    grizzly.remote.sealed_claim(&undo, &[0; 32]);
    let nb: [u8; 32] = URL_SAFE_NO_PAD
        .decode(answer["nonce"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let code = found::code(&key_of(&laptop), &key_of(&grizzly), &[4; 32], &nb);
    grizzly.remote.confirm(&id, true, Some(&code)).unwrap();
    crate::linked::remove(&grizzly.log, &me).unwrap();
    claim_and(None);
    let (id, _) = invite_here(&grizzly);
    assert!(grizzly.remote.advertising(&id), "one miss since the yes");
    grizzly.remote.cancel_pairing(&id).unwrap();
    // Two in a row: paste only, for ten minutes.
    claim_and(None);
    let (id, link) = invite_here(&grizzly);
    assert!(!grizzly.remote.advertising(&id));
    assert_eq!(air.advertised().len(), 0);
    // The paste still works.
    let pasted = laptop.remote.link_with(&link).await.unwrap();
    assert_eq!(pasted.desk_id, grizzly.remote.status_desktop_id());
    assert!(grizzly.remote.found.paste_only(now() + 9 * 60_000));
    assert!(!grizzly.remote.found.paste_only(now() + 10 * 60_000 + 1));
}

// D.3 The claim

#[tokio::test]

async fn nearby_membership_needs_both_windows_to_approve() {
    for (approve_here, approve_there) in [(true, true), (false, true), (true, false)] {
        let air = Air::new();
        let (home, peer) = two(&air).await;
        home.remote.space_setup(Some("Home"), None).unwrap();
        let (id, _) = invite_here(&peer);
        let row = found_by(&home).await.remove(0);
        let claim = home.remote.link_found(row).await.unwrap();
        peer.remote
            .confirm_nearby(&id, true, Some(&claim.code), approve_there)
            .unwrap();
        until("peer took code", || {
            home.remote.found_was_taken(&claim.desk_id, &claim.claim_id)
        })
        .await;
        home.remote
            .settle_nearby(
                &claim.desk_id,
                &claim.key,
                &claim.claim_id,
                Some(true),
                approve_here,
            )
            .await
            .unwrap();
        until("linked", || {
            knows(&home, "Lou") && knows(&peer, "Clementine")
        })
        .await;
        let expected = approve_here && approve_there;
        assert_eq!(home.remote.member(&claim.key).is_some(), expected);
        assert_eq!(peer.remote.member(&b64(&key_of(&home))).is_some(), expected);
    }
}

#[tokio::test]
async fn a_found_claim_links_and_both_desks_compute_the_same_code() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let (id, _) = invite_here(&grizzly);
    let rows = found_by(&laptop).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, b64(&key_of(&grizzly)));
    let invited = laptop.remote.link_found(rows[0].clone()).await.unwrap();
    assert_eq!(invited.desk_id, grizzly.remote.status_desktop_id());
    assert_eq!(invited.code.len(), 6);
    // Grizzly's card says who, and is confirmed by the code the laptop
    // shows: one code on both.
    let shown = grizzly.remote.pairing_claim(&id).unwrap().unwrap();
    assert!(shown.found);
    assert_eq!(shown.kind, PairKind::Desk);
    grizzly
        .remote
        .confirm(&id, true, Some(&invited.code))
        .unwrap();
    // The laptop learns that grizzly took it, then its person presses Done.
    until("grizzly took the code", || {
        laptop
            .remote
            .found_was_taken(&invited.desk_id, &invited.claim_id)
    })
    .await;
    let settled = laptop
        .remote
        .link_settle(&invited.desk_id, &invited.key, &invited.claim_id, None)
        .await
        .unwrap();
    assert_eq!(settled, json!({"taken": true}));
    laptop
        .remote
        .link_settle(
            &invited.desk_id,
            &invited.key,
            &invited.claim_id,
            Some(true),
        )
        .await
        .unwrap();
    until("linked both ways", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
    let kept = record(&laptop, &grizzly).unwrap();
    assert!(!kept.found);
    assert_eq!(kept.unconfirmed, None);
    assert_eq!(kept.key, Some(b64(&key_of(&grizzly))));
    assert_eq!(
        record(&grizzly, &laptop).unwrap().key,
        Some(b64(&key_of(&laptop)))
    );
}

#[tokio::test]
async fn the_found_code_ignores_the_handshake_hash() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let me = laptop.remote.status_desktop_id();
    let na = [9u8; 32];
    let (id, _) = invite_here(&grizzly);
    let Claimed::Linked(undo, Some(answer)) = grizzly
        .remote
        .claim_v2(&key_of(&laptop), &found_claim(&na, &me), loopback_peer())
        .unwrap()
    else {
        panic!("taken");
    };
    let nb: [u8; 32] = URL_SAFE_NO_PAD
        .decode(answer["nonce"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    // Two handshakes over the same keys and nonces: one code, whatever
    // either hash was.
    let code = found::code(&key_of(&laptop), &key_of(&grizzly), &na, &nb);
    grizzly.remote.sealed_claim(&undo, &[0x11; 32]);
    grizzly.remote.sealed_claim(&undo, &[0x22; 32]);
    assert_ne!(
        sealed::pair_code(&[0x11; 32]),
        sealed::pair_code(&[0x22; 32])
    );
    grizzly.remote.confirm(&id, true, Some(&code)).unwrap();
    assert_eq!(record(&grizzly, &laptop).unwrap().unconfirmed, None);
}

#[tokio::test]
async fn an_impostor_between_two_desks_gets_two_different_codes() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    // Mallory copies grizzly's commitment into an advertisement under her
    // own key, takes the laptop's claim and its nonce, and makes her own
    // claim at grizzly with the very same nonce. Grizzly's answer gives her
    // the nonce that opens the commitment the laptop holds, so both claims
    // go through.
    let (_, mallory) = sealed::keypair().unwrap();
    let (id, _) = invite_here(&grizzly);
    let na = [5u8; 32];
    let Claimed::Linked(undo, Some(answer)) = grizzly
        .remote
        .claim_v2(
            &mallory,
            &found_claim(&na, &uuid::Uuid::new_v4().to_string()),
            loopback_peer(),
        )
        .unwrap()
    else {
        panic!("taken");
    };
    grizzly.remote.sealed_claim(&undo, &[0; 32]);
    let nb: [u8; 32] = URL_SAFE_NO_PAD
        .decode(answer["nonce"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    // What the laptop shows: its own key, the key it pinned (Mallory's),
    // and the two nonces. Grizzly heard Mallory's key from its handshake.
    let laptop_shows = found::code(&key_of(&laptop), &mallory, &na, &nb);
    assert_eq!(
        grizzly.remote.confirm(&id, true, Some(&laptop_shows)),
        Err(found::CODE_MISMATCH.into())
    );
    assert_eq!(crate::linked::records(&grizzly.log).len(), 0);
    // And the two codes differ by the keys alone.
    assert_ne!(
        laptop_shows,
        found::code(&mallory, &key_of(&grizzly), &na, &nb)
    );
}

#[tokio::test]
async fn a_found_claim_is_refused_on_a_window_that_is_not_advertising() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    // Grizzly's window was opened from an owner seat: never advertised.
    let window = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let row = FoundDesk {
        name: "Lou".into(),
        key: b64(&key_of(&grizzly)),
        commit: b64(&found::commitment(&[0; 32])),
        at: vec![grizzly.remote.status().endpoint.unwrap()],
        generation: crate::remote::floor::FLOOR,
    };
    assert_eq!(
        laptop.remote.link_found(row).await.unwrap_err(),
        found::NOT_VERIFIED
    );
    assert!(record(&laptop, &grizzly).is_none());
    assert!(record(&grizzly, &laptop).is_none());
    // Its window is still open, for the paste.
    assert_eq!(grizzly.remote.pairing_claim(&window.id).unwrap(), None);
    laptop.remote.link_with(&window.link).await.unwrap();
}

#[tokio::test]
async fn a_found_claim_through_the_relay_or_from_off_the_network_is_refused() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    air.set_network(
        &[("lo0", "127.0.0.1", 8), ("en0", "192.168.1.5", 24)],
        Some("192.168.1.5"),
    );
    let me = laptop.remote.status_desktop_id();
    let (id, _) = invite_here(&grizzly);
    for peer in [
        None,
        Some("192.168.2.9"),
        Some("8.8.8.8"),
        Some("100.64.0.9"),
        Some("169.254.1.1"),
        Some("fe80::1"),
        Some("fd00::9"),
    ] {
        // Answered as a closed window is: nothing says one is open.
        let claimed = grizzly.remote.claim_v2(
            &key_of(&laptop),
            &found_claim(&[2; 32], &me),
            peer.map(|peer| peer.parse().unwrap()),
        );
        assert_eq!(
            claimed.err().as_deref(),
            Some("Pairing is closed."),
            "{peer:?} is not on this network"
        );
        assert!(grizzly.remote.advertising(&id));
    }
    assert!(record(&grizzly, &laptop).is_none());
    // From this desk's own network, on its own listener: taken.
    let claimed = grizzly
        .remote
        .claim_v2(
            &key_of(&laptop),
            &found_claim(&[2; 32], &me),
            Some("192.168.1.77".parse().unwrap()),
        )
        .unwrap();
    assert!(matches!(claimed, Claimed::Linked(_, Some(_))));
}

/// The same refusal through a real relay: the relay door carries no peer
/// address, so a found claim through it is refused, and the same claim at
/// the desk's own listener is taken.
#[tokio::test]
async fn a_found_claim_through_a_real_relay_is_refused_and_at_the_listener_is_taken() {
    let air = Air::new();
    let (_relay_root, relay, _) = super::relay::served().await;
    let home = desk("lou", "Lou").await;
    home.remote.use_network(air.network());
    let invitation = relay.pairing_v2(DeviceRole::Owner).unwrap();
    let server = client::Client::new(home.store.clone())
        .pair(&invitation.payload, "Home")
        .await
        .unwrap();
    fs::write(
        home.root.path().join("desks.json"),
        serde_json::to_vec(&vec![server.clone()]).unwrap(),
    )
    .unwrap();
    home.remote.relay_through(Some(server.desk_id)).unwrap();
    until("home stands in on the relay", || {
        home.remote
            .status()
            .relay
            .is_some_and(|relay| relay.url.is_some())
    })
    .await;
    let laptop = desk("clementine", "Clementine").await;
    let made = home
        .remote
        .desk_invitation_here(Some(DeviceRole::Owner))
        .unwrap();
    let id = made["id"].as_str().unwrap().to_owned();
    assert!(home.remote.advertising(&id));
    let mut through: crate::contract::PairingPayload =
        serde_json::from_value(made["payload"].clone()).unwrap();
    assert!(through.relay.is_some());
    let direct = through.url.clone();
    through.url = "https://127.0.0.1:9".into();
    through.public = None;
    let (private, _) = laptop.remote.noise_keys().unwrap();
    let claim = json!({
        "found": b64(&[6; 32]),
        "name": "Laptop",
        "purpose": "link",
        "deskId": laptop.remote.status_desktop_id(),
    });
    // Ended unanswered, as a claim of a closed window is.
    let refused = client::claim_as(&through, &private, &claim)
        .await
        .unwrap_err();
    assert!(home.remote.advertising(&id));
    // A pasted claim with a secret that is not this window's is the same
    // closed window.
    let pasted = json!({
        "secret": "not-this-window",
        "name": "Laptop",
        "purpose": "link",
        "deskId": laptop.remote.status_desktop_id(),
    });
    let closed = client::claim_as(&through, &private, &pasted)
        .await
        .unwrap_err();
    assert_eq!(refused, closed);
    assert!(home.remote.advertising(&id));
    // The same claim at home's own listener is taken.
    through.url = direct;
    through.relay = None;
    let (reply, _) = client::claim_as(&through, &private, &claim).await.unwrap();
    let reply: Value = serde_json::from_slice(&reply).unwrap();
    assert!(reply["found"]["nonce"].is_string(), "{reply}");
}

#[tokio::test]
async fn a_claim_with_both_a_secret_and_a_nonce_or_neither_is_invalid() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let made = grizzly
        .remote
        .desk_invitation_here(Some(DeviceRole::Owner))
        .unwrap();
    let secret = made["payload"]["secret"].as_str().unwrap();
    let me = laptop.remote.status_desktop_id();
    for claim in [
        json!({"secret": secret, "found": b64(&[1; 32]), "name": "A", "purpose": "link", "deskId": me}),
        json!({"name": "A", "purpose": "link", "deskId": me}),
        json!({"found": b64(&[1; 31]), "name": "A", "purpose": "link", "deskId": me}),
        json!({"found": "not base64!", "name": "A", "purpose": "link", "deskId": me}),
    ] {
        assert_eq!(
            grizzly
                .remote
                .claim_v2(
                    &key_of(&laptop),
                    claim.to_string().as_bytes(),
                    loopback_peer()
                )
                .err(),
            Some("Invalid pairing claim.".into()),
            "{claim}"
        );
    }
    assert!(record(&grizzly, &laptop).is_none());
}

#[tokio::test]
async fn the_nonce_is_revealed_once_and_the_window_never_reopens() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let me = laptop.remote.status_desktop_id();
    let made = grizzly
        .remote
        .desk_invitation_here(Some(DeviceRole::Owner))
        .unwrap();
    let id = made["id"].as_str().unwrap().to_owned();
    let secret = made["payload"]["secret"].as_str().unwrap().to_owned();
    let Claimed::Linked(undo, Some(_)) = grizzly
        .remote
        .claim_v2(
            &key_of(&laptop),
            &found_claim(&[1; 32], &me),
            loopback_peer(),
        )
        .unwrap()
    else {
        panic!("taken");
    };
    // The answer could not be sent: what the claim made is taken back, and
    // the window, whose nonce may be out, is closed, not opened again.
    grizzly.remote.unclaim_v2(undo);
    assert!(record(&grizzly, &laptop).is_none());
    assert!(grizzly.remote.pairing_claim(&id).is_err());
    assert!(!grizzly.remote.advertising(&id));
    for claim in [
        found_claim(&[1; 32], &me),
        json!({"secret": secret, "name": "A", "purpose": "link", "deskId": me})
            .to_string()
            .into_bytes(),
    ] {
        assert_eq!(
            grizzly
                .remote
                .claim_v2(&key_of(&laptop), &claim, loopback_peer())
                .err(),
            Some("Pairing is closed.".into())
        );
    }
    // A no closes it too, as every desk invitation's claim does.
    let (id, _) = invite_here(&grizzly);
    let Claimed::Linked(undo, _) = grizzly
        .remote
        .claim_v2(
            &key_of(&laptop),
            &found_claim(&[2; 32], &me),
            loopback_peer(),
        )
        .unwrap()
    else {
        panic!("taken");
    };
    grizzly.remote.sealed_claim(&undo, &[0; 32]);
    grizzly.remote.confirm(&id, false, None).unwrap();
    assert!(grizzly.remote.pairing_claim(&id).is_err());
}

#[tokio::test]
async fn a_refused_found_claim_carries_no_nonce() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    // A window not advertised refuses a found claim over the real listener:
    // the answer is the refusal, and nothing else.
    let window = grizzly
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let (private, _) = laptop.remote.noise_keys().unwrap();
    let claim = json!({
        "found": b64(&[8; 32]),
        "name": "Laptop",
        "purpose": "link",
        "deskId": laptop.remote.status_desktop_id(),
    });
    let refused = client::claim_found(
        &[grizzly.remote.status().endpoint.unwrap()],
        &private,
        &key_of(&grizzly),
        &claim.to_string(),
    )
    .await
    .unwrap_err();
    assert_eq!(refused, "The desk did not authenticate this device.");
    // A found claim on a phone's window, advertised by force or not, too.
    assert_eq!(grizzly.remote.pairing_claim(&window.id).unwrap(), None);
    let phone = grizzly.remote.pairing_v2(DeviceRole::Owner).unwrap();
    grizzly.remote.advertise(&phone.id);
    assert_eq!(
        grizzly
            .remote
            .claim_v2(
                &key_of(&laptop),
                &found_claim(&[8; 32], &laptop.remote.status_desktop_id()),
                loopback_peer()
            )
            .err()
            .as_deref(),
        Some("Pairing is closed.")
    );
    assert!(record(&grizzly, &laptop).is_none());
}

#[tokio::test]
async fn a_reply_that_does_not_open_the_commitment_stores_nothing() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    invite_here(&grizzly);
    let mut row = found_by(&laptop).await.remove(0);
    row.commit = b64(&found::commitment(&[0xAA; 32]));
    assert_eq!(
        laptop.remote.link_found(row).await.unwrap_err(),
        found::NOT_VERIFIED
    );
    assert!(record(&laptop, &grizzly).is_none());
    assert_eq!(crate::linked::records(&laptop.log).len(), 0);
}

// D.4 Confirming

#[tokio::test]
async fn the_inviting_desk_confirms_only_by_the_typed_code() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let (id, _) = invite_here(&grizzly);
    let row = found_by(&laptop).await.remove(0);
    let invited = laptop.remote.link_found(row).await.unwrap();
    // A yes with no code spends nothing.
    assert_eq!(
        grizzly.remote.confirm(&id, true, None),
        Err("Type the code that desk shows.".into())
    );
    assert!(grizzly.remote.pairing_claim(&id).unwrap().is_some());
    assert!(record(&grizzly, &laptop).unwrap().unconfirmed.is_some());
    // The code, typed with spaces, is the yes.
    let spaced = format!("{} {}", &invited.code[..3], &invited.code[3..]);
    grizzly.remote.confirm(&id, true, Some(&spaced)).unwrap();
    assert_eq!(record(&grizzly, &laptop).unwrap().unconfirmed, None);
}

#[tokio::test]
async fn the_code_of_a_found_claim_is_never_sent_to_a_window() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let (id, _) = invite_here(&grizzly);
    let row = found_by(&laptop).await.remove(0);
    let invited = laptop.remote.link_found(row).await.unwrap();
    let shown = grizzly.remote.pairing_claim(&id).unwrap().unwrap();
    assert_eq!(shown.code, None);
    assert!(shown.found);
    // As `remote.pairing`'s poll says it, to any seat.
    let polled = grizzly.remote.pairing(None, None, Some(id), false).unwrap();
    assert_eq!(polled["found"], true, "{polled}");
    assert!(polled.get("code").is_none(), "{polled}");
    assert!(!polled.to_string().contains(&invited.code));
}

#[tokio::test]
async fn a_wrong_typed_code_deletes_the_claim_in_one_try() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let (id, _) = invite_here(&grizzly);
    let row = found_by(&laptop).await.remove(0);
    let invited = laptop.remote.link_found(row).await.unwrap();
    let wrong = if invited.code == "000000" {
        "000001"
    } else {
        "000000"
    };
    assert_eq!(
        grizzly.remote.confirm(&id, true, Some(wrong)),
        Err(found::CODE_MISMATCH.into())
    );
    assert!(record(&grizzly, &laptop).is_none());
    assert_eq!(
        grizzly.remote.confirm(&id, true, Some(&invited.code)),
        Err("Nothing to confirm.".into())
    );
    assert!(record(&grizzly, &laptop).is_none());
}

#[tokio::test]
async fn a_pasted_claim_on_an_advertised_window_is_confirmed_as_before() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let (id, link) = invite_here(&grizzly);
    assert!(grizzly.remote.advertising(&id));
    let claimed = laptop.remote.link_with(&link).await.unwrap();
    let shown = grizzly.remote.pairing_claim(&id).unwrap().unwrap();
    assert!(!shown.found);
    assert_eq!(shown.code, Some(claimed.code));
    grizzly.remote.confirm(&id, true, None).unwrap();
    until("linked both ways", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
}

#[tokio::test]
async fn a_found_link_is_not_confirmed_by_an_accepted_dial_and_says_nothing_until_settled() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let there = grizzly.remote.status_desktop_id();
    let (id, _) = invite_here(&grizzly);
    let row = found_by(&laptop).await.remove(0);
    let invited = laptop.remote.link_found(row).await.unwrap();
    assert_eq!(
        laptop
            .remote
            .link_settle(&there, &invited.key, &invited.claim_id, None)
            .await
            .unwrap(),
        json!({"taken": false})
    );
    assert_eq!(
        laptop
            .remote
            .link_settle(&there, &invited.key, &invited.claim_id, Some(true))
            .await,
        Err("That desk hasn't taken the code.".into())
    );
    grizzly
        .remote
        .confirm(&id, true, Some(&invited.code))
        .unwrap();
    until("grizzly took the code", || {
        laptop.remote.found_was_taken(&there, &invited.claim_id)
    })
    .await;
    // Accepted there, and still waiting here: nothing listed, nothing said.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let waiting = record(&laptop, &grizzly).unwrap();
    assert!(waiting.found);
    assert!(waiting.unconfirmed.is_some());
    assert_eq!(laptop.remote.desk_links().unwrap().len(), 0);
    assert!(!laptop.room.links().is_open(&there));
    assert!(!knows(&grizzly, "Clementine"), "the laptop said nothing");
    assert!(!knows(&laptop, "Lou"));
    // Done.
    assert!(crate::spaces::current(&laptop.log).is_none());
    assert!(crate::spaces::current(&grizzly.log).is_none());
    laptop
        .remote
        .link_settle(&there, &invited.key, &invited.claim_id, Some(true))
        .await
        .unwrap();
    until("linked both ways", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
    assert!(crate::linked::confirmed(&laptop.log, &there));
    assert_eq!(
        crate::spaces::current(&laptop.log).unwrap().id,
        crate::spaces::current(&grizzly.log).unwrap().id
    );
}

#[tokio::test]
async fn an_unsettled_found_link_is_deleted() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let there = grizzly.remote.status_desktop_id();
    // No, before that desk took the code.
    let (id, _) = invite_here(&grizzly);
    let row = found_by(&laptop).await.remove(0);
    let invited = laptop.remote.link_found(row).await.unwrap();
    laptop
        .remote
        .link_settle(&there, &invited.key, &invited.claim_id, Some(false))
        .await
        .unwrap();
    assert!(record(&laptop, &grizzly).is_none());
    assert_eq!(
        laptop
            .remote
            .link_settle(&there, &invited.key, &invited.claim_id, None)
            .await,
        Err("That link ended.".into())
    );
    grizzly.remote.confirm(&id, false, None).unwrap();
    // No, after it did: it is told, and deletes it too.
    let (id, _) = invite_here(&grizzly);
    let row = found_by(&laptop).await.remove(0);
    let invited = laptop.remote.link_found(row).await.unwrap();
    grizzly
        .remote
        .confirm(&id, true, Some(&invited.code))
        .unwrap();
    until("grizzly took the code", || {
        laptop.remote.found_was_taken(&there, &invited.claim_id)
    })
    .await;
    laptop
        .remote
        .link_settle(&there, &invited.key, &invited.claim_id, Some(false))
        .await
        .unwrap();
    assert!(record(&laptop, &grizzly).is_none());
    until("grizzly deleted it too", || {
        record(&grizzly, &laptop).is_none()
    })
    .await;
    // Left alone, it lapses as any unconfirmed link does.
    let (_, _) = invite_here(&grizzly);
    let row = found_by(&laptop).await.remove(0);
    laptop.remote.link_found(row).await.unwrap();
    assert!(record(&laptop, &grizzly).is_some());
    laptop.remote.sweep_unconfirmed(now() + 6 * 60_000 + 1);
    assert!(record(&laptop, &grizzly).is_none());
}

// D.2 Looking

fn txt(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

/// A well-formed row's fields, under `key`.
fn fields(key: &[u8; 32], name: &str) -> Vec<(String, String)> {
    txt(&[
        ("v", "1"),
        ("kind", "desk"),
        ("name", name),
        ("key", &b64(key)),
        ("c", &b64(&[1; 32])),
        ("gen", &crate::remote::floor::FLOOR.to_string()),
    ])
}

fn home() -> Vec<Subnet> {
    vec![
        Subnet {
            ip: IpAddr::from([192, 168, 1, 5]),
            prefix: 24,
        },
        Subnet {
            ip: "fd12:3456::5".parse().unwrap(),
            prefix: 64,
        },
    ]
}

#[test]
fn a_look_keeps_only_private_on_link_bare_addresses() {
    let heard = |addresses: &[&str], port: u16| Heard {
        port,
        addresses: addresses.iter().map(|ip| ip.parse().unwrap()).collect(),
        txt: fields(&[2; 32], "Lou"),
    };
    let own = b64(&[9; 32]);
    let kept = |heard: &Heard| heard_row(heard, &own, &home(), false).map(|row| row.at);
    // Loopback, link-local, public, another subnet, a carrier-grade address:
    // none kept, so no row.
    for bad in [
        "127.0.0.1",
        "::1",
        "169.254.4.4",
        "fe80::4",
        "8.8.8.8",
        "2001:db8::4",
        "192.168.2.4",
        "10.0.0.4",
        "fd99::4",
        "100.64.0.4",
        "0.0.0.0",
    ] {
        assert_eq!(kept(&heard(&[bad], 8788)), None, "{bad}");
    }
    // Port 80: none.
    assert_eq!(kept(&heard(&["192.168.1.9"], 80)), None);
    // Kept: on this network only, IPv4 first, at most two.
    assert_eq!(
        kept(&heard(
            &[
                "8.8.8.8",
                "fd12:3456::9",
                "192.168.1.9",
                "192.168.1.10",
                "127.0.0.1"
            ],
            8788
        )),
        Some(vec![
            "https://192.168.1.9:8788".to_owned(),
            "https://192.168.1.10:8788".to_owned()
        ])
    );
    assert_eq!(
        kept(&heard(&["fd12:3456::9", "::ffff:192.168.1.9"], 8788)),
        Some(vec![
            "https://192.168.1.9:8788".to_owned(),
            "https://[fd12:3456::9]:8788".to_owned()
        ])
    );
    // A row handed back with a host name or a path is no row.
    let good = heard_row(&heard(&["192.168.1.9"], 8788), &own, &home(), false).unwrap();
    for at in [
        "https://lou.local:8788",
        "https://192.168.1.9:8788/v2/pair",
        "http://192.168.1.9:8788",
        "https://192.168.1.9:80",
        "https://user@192.168.1.9:8788",
    ] {
        let row = FoundDesk {
            at: vec![at.into()],
            ..good.clone()
        };
        assert_eq!(handed_back(&row, &own, &home(), false), None, "{at}");
    }
}

#[test]
fn a_look_drops_malformed_rows_and_this_desk_itself() {
    let own_key = [9u8; 32];
    let own = b64(&own_key);
    let at = |txt: Vec<(String, String)>| Heard {
        port: 8788,
        addresses: vec!["192.168.1.9".parse().unwrap()],
        txt,
    };
    let good = fields(&[2; 32], "Lou");
    assert!(heard_row(&at(good.clone()), &own, &home(), false).is_some());
    let with = |key: &str, value: &str| {
        let mut txt = good.clone();
        txt.retain(|(k, _)| k != key);
        txt.push((key.to_owned(), value.to_owned()));
        txt
    };
    let without = |key: &str| {
        let mut txt = good.clone();
        txt.retain(|(k, _)| k != key);
        txt
    };
    for (what, txt) in [
        ("v 2", with("v", "2")),
        ("no v", without("v")),
        ("a phone", with("kind", "phone")),
        ("no kind", without("kind")),
        ("a short key", with("key", &b64(&[2; 31]))),
        ("a long key", with("key", &b64(&[2; 33]))),
        ("a key not base64", with("key", "!!!!")),
        ("no key", without("key")),
        ("a short commitment", with("c", &b64(&[1; 16]))),
        ("no commitment", without("c")),
        (
            "an older desk",
            with("gen", &(crate::remote::floor::FLOOR - 1).to_string()),
        ),
        ("no generation", without("gen")),
        ("a generation not a number", with("gen", "53a")),
        ("this desk itself", fields(&own_key, "Me")),
    ] {
        assert_eq!(heard_row(&at(txt), &own, &home(), false), None, "{what}");
    }
}

#[tokio::test]
async fn a_look_keeps_eight_rows_one_per_key_and_plain_names_of_forty() {
    let air = Air::new();
    let laptop = desk("clementine", "Clementine").await;
    laptop.remote.use_network(air.network());
    let say = |key: u8, name: &str| {
        air.say(Heard {
            port: 8788,
            addresses: vec!["127.0.0.1".parse().unwrap()],
            txt: fields(&[key; 32], name),
        });
    };
    say(1, "Lou\u{202e}\u{7} desk");
    say(1, "Lou again");
    say(2, "");
    say(3, &"x".repeat(100));
    for key in 4..=12 {
        say(key, &format!("Desk {key}"));
    }
    let look = laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    let mut rows = Vec::new();
    until("eight rows", || {
        rows = laptop
            .remote
            .discover(Some(look.id.clone()), false, CancellationToken::new())
            .unwrap()
            .desks;
        rows.len() >= 8
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let rows = laptop
        .remote
        .discover(Some(look.id.clone()), false, CancellationToken::new())
        .unwrap()
        .desks;
    assert_eq!(rows.len(), found::ROWS_MAX);
    let mut keys: Vec<&str> = rows.iter().map(|row| row.key.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 8);
    assert_eq!(rows[0].key, b64(&[1; 32]));
    assert_eq!(
        rows[0].name,
        crate::linked::plain("Lou\u{202e}\u{7} desk", 40)
    );
    assert!(!rows[0].name.contains('\u{202e}'));
    assert_eq!(rows[1].name, "Desk");
    assert!(rows[2].name.chars().count() <= 40);
    for row in &rows {
        assert!(row.name.chars().count() <= 40);
        assert!(row.name.chars().all(|c| !c.is_control()));
    }
}

#[tokio::test]
async fn a_look_ends_in_two_seconds_and_leaves_no_thread_or_socket() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    // Virtual time only while nothing waits on a real socket.
    tokio::time::pause();
    let closed = CancellationToken::new();
    let look = laptop.remote.discover(None, false, closed.clone()).unwrap();
    until("the look starts", || air.looks() == 1).await;
    let started = tokio::time::Instant::now();
    // It asks for two seconds, then only listens: no query after.
    tokio::time::sleep_until(started + Duration::from_millis(1800)).await;
    assert_eq!(air.asking(), 1);
    tokio::time::sleep_until(started + Duration::from_millis(2100)).await;
    assert_eq!(air.asking(), 0);
    assert_eq!(air.looks(), 1);
    // A desk that opens its invitation while the page is open is heard.
    invite_here(&grizzly);
    until("heard while listening", || {
        !laptop
            .remote
            .discover(Some(look.id.clone()), false, CancellationToken::new())
            .unwrap()
            .desks
            .is_empty()
    })
    .await;
    assert_eq!(air.looks_started(), 1, "no retry");
    // Two minutes at most; then nothing of it is left.
    tokio::time::sleep_until(started + Duration::from_secs(119)).await;
    assert_eq!(air.looks(), 1);
    tokio::time::sleep_until(started + Duration::from_secs(121)).await;
    until("the look ended", || air.looks() == 0).await;
    let ended = laptop
        .remote
        .discover(Some(look.id.clone()), false, CancellationToken::new())
        .unwrap();
    assert!(!ended.listening);
    assert_eq!(air.looks_started(), 1, "no retry");
    tokio::time::resume();
    // Closing the page ends one at once, and so does a stop, a row pressed,
    // or another look.
    let look = laptop.remote.discover(None, false, closed.clone()).unwrap();
    until("the look starts", || air.looks() == 1).await;
    closed.cancel();
    until("closed with the page", || air.looks() == 0).await;
    let look_two = laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    until("the look starts", || air.looks() == 1).await;
    let stopped = laptop
        .remote
        .discover(Some(look_two.id.clone()), true, CancellationToken::new())
        .unwrap();
    assert!(!stopped.listening);
    until("stopped", || air.looks() == 0).await;
    laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    until("the look starts", || air.looks() == 1).await;
    laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    until("one look at a time", || {
        air.looks() == 1 && air.looks_started() == 5
    })
    .await;
    let rows = found_by(&laptop).await;
    let _ = laptop.remote.link_found(rows[0].clone()).await;
    until("a row pressed ends it", || air.looks() == 0).await;
    assert!(
        !laptop
            .remote
            .discover(Some(look.id), false, CancellationToken::new())
            .unwrap()
            .listening
    );
}

#[tokio::test]
async fn a_look_is_empty_when_the_network_refuses() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    air.refuse();
    // The invitation is made, with no advertisement and no error.
    let (id, _) = invite_here(&grizzly);
    assert!(!grizzly.remote.advertising(&id));
    // The look answers empty, and then not listening: no error, no retry.
    let look = laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    until("the look gave up", || {
        !laptop
            .remote
            .discover(Some(look.id.clone()), false, CancellationToken::new())
            .unwrap()
            .listening
    })
    .await;
    let ended = laptop
        .remote
        .discover(Some(look.id), false, CancellationToken::new())
        .unwrap();
    assert_eq!(ended.desks.len(), 0);
    assert_eq!(air.looks_started(), 0);
    // A look with no private interface is as empty.
    let air = Air::new();
    air.set_network(&[("en0", "203.0.113.4", 24)], Some("203.0.113.4"));
    let laptop = desk("clementine", "Clementine").await;
    laptop.remote.use_network(air.network());
    let look = laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    until("the look gave up", || {
        !laptop
            .remote
            .discover(Some(look.id.clone()), false, CancellationToken::new())
            .unwrap()
            .listening
    })
    .await;
    assert_eq!(air.looks_started(), 0);
}

#[tokio::test]
async fn a_row_handed_back_by_the_window_is_checked_again() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let (id, _) = invite_here(&grizzly);
    let row = found_by(&laptop).await.remove(0);
    let own = b64(&key_of(&laptop));
    let mut bad = Vec::new();
    let mut changed = |change: &dyn Fn(&mut FoundDesk)| {
        let mut row = row.clone();
        change(&mut row);
        bad.push(row);
    };
    changed(&|row| row.at = vec!["https://8.8.8.8:8788".into()]);
    changed(&|row| row.at = vec!["https://lou.local:8788".into()]);
    changed(&|row| row.at = vec![format!("{}/v2/pair", row.at[0])]);
    changed(&|row| row.at = Vec::new());
    changed(&|row| row.at = vec![row.at[0].clone(); 3]);
    changed(&|row| row.at.push("https://8.8.8.8:8788".into()));
    changed(&|row| row.key = b64(&[2; 31]));
    changed(&|row| row.commit = "!!".into());
    changed(&|row| row.generation = crate::remote::floor::FLOOR - 1);
    let mine = own.clone();
    changed(&move |row| row.key = mine.clone());
    for row in bad {
        assert_eq!(handed_back(&row, &own, &[], true), None, "{:?}", row.at);
        assert_eq!(
            laptop.remote.link_found(row).await.unwrap_err(),
            found::NOT_VERIFIED
        );
    }
    // Nothing went out for any of them: grizzly's window is untouched.
    assert_eq!(grizzly.remote.pairing_claim(&id).unwrap(), None);
    assert!(grizzly.remote.advertising(&id));
    assert_eq!(crate::linked::records(&laptop.log).len(), 0);
    // A name is made plain again, whatever the window sent.
    let renamed = FoundDesk {
        name: "Lou\u{7}\u{202e}".into(),
        ..row.clone()
    };
    assert_eq!(
        handed_back(&renamed, &own, &[], true).unwrap().name,
        crate::linked::plain("Lou\u{7}\u{202e}", 40)
    );
}

// Review: one network, and a bounded look

fn subnet(ip: &str, prefix: u8) -> Subnet {
    Subnet {
        ip: ip.parse().unwrap(),
        prefix,
    }
}

fn heard_at(ip: &str, key: u8, name: &str) -> Heard {
    Heard {
        port: 8788,
        addresses: vec![ip.parse().unwrap()],
        txt: fields(&[key; 32], name),
    }
}

/// What `desk`'s look `id` answers now.
fn read(desk: &Linked, id: &str) -> crate::contract::DeskDiscovery {
    desk.remote
        .discover(Some(id.to_owned()), false, CancellationToken::new())
        .unwrap()
}

/// Discovery keeps to the one network the default route is on: never a
/// bridge to a teammate's computer, a VPN or a tunnel this computer also
/// has. Not advertised on, not looked on, no claim and no row from it.
#[tokio::test]
async fn discovery_stays_on_the_default_routes_network() {
    // A Mac like the one this was found on: Ethernet with the default
    // route, two bridges to teammates' computers, a tunnel.
    let interfaces = [
        ("lo0", "127.0.0.1", 8),
        ("en0", "192.168.1.5", 24),
        ("en0", "fd12:3456::5", 64),
        ("en0", "fe80::5", 64),
        ("bridge100", "192.168.64.1", 24),
        ("bridge101", "192.168.58.1", 24),
        ("utun4", "10.8.0.2", 24),
    ];
    let air = Air::new();
    air.set_network(&interfaces, Some("192.168.1.5"));
    let network = air.network();
    let one = found::home(&network.interfaces(), network.route(), false);
    assert_eq!(one, [subnet("192.168.1.5", 24), subnet("fd12:3456::5", 64)]);
    // Advertised there alone, though the listener is on every interface.
    let endpoints: Vec<String> = [
        "192.168.64.1",
        "192.168.1.5",
        "192.168.58.1",
        "10.8.0.2",
        "fd12:3456::5",
    ]
    .iter()
    .map(|host| network::endpoint(host, 8788))
    .collect();
    let (_, advertised) = advertised_addresses(&endpoints, &one, false).unwrap();
    let advertised: Vec<String> = advertised.iter().map(ToString::to_string).collect();
    assert_eq!(advertised, ["192.168.1.5", "fd12:3456::5"]);

    let (laptop, grizzly) = two(&air).await;
    // Looked on there alone; a row at a bridge's address is dropped.
    air.say(heard_at("192.168.64.7", 2, "Bridged"));
    air.say(heard_at("10.8.0.9", 3, "Tunnelled"));
    air.say(heard_at("192.168.1.9", 4, "Home"));
    let look = laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    until("a row is found", || {
        !read(&laptop, &look.id).desks.is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let rows = read(&laptop, &look.id).desks;
    let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["Home"]);
    let on: Vec<String> = air.looked_on()[0].iter().map(ToString::to_string).collect();
    assert_eq!(on, ["192.168.1.5", "fd12:3456::5"]);
    // A found claim from a bridge's or the tunnel's subnet is answered as
    // a closed window; from the default route's, taken.
    let me = laptop.remote.status_desktop_id();
    let (id, _) = invite_here(&grizzly);
    assert!(grizzly.remote.advertising(&id));
    for peer in ["192.168.64.7", "192.168.58.9", "10.8.0.9"] {
        let claimed = grizzly.remote.claim_v2(
            &key_of(&laptop),
            &found_claim(&[2; 32], &me),
            Some(peer.parse().unwrap()),
        );
        assert_eq!(
            claimed.err().as_deref(),
            Some("Pairing is closed."),
            "{peer}"
        );
        assert!(grizzly.remote.advertising(&id));
    }
    let claimed = grizzly
        .remote
        .claim_v2(
            &key_of(&laptop),
            &found_claim(&[2; 32], &me),
            Some("192.168.1.77".parse().unwrap()),
        )
        .unwrap();
    assert!(matches!(claimed, Claimed::Linked(_, Some(_))));
    // A row handed back at a bridge's address is not claimed.
    let bridged = FoundDesk {
        at: vec!["https://192.168.64.7:8788".into()],
        ..rows[0].clone()
    };
    assert_eq!(
        laptop.remote.link_found(bridged).await.unwrap_err(),
        found::NOT_VERIFIED
    );
    // No default route: nothing advertised, and an empty look.
    air.set_network(&interfaces, None);
    let (id, _) = invite_here(&grizzly);
    assert!(!grizzly.remote.advertising(&id));
    let started = air.looks_started();
    let look = laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    until("the look gave up", || !read(&laptop, &look.id).listening).await;
    assert_eq!(read(&laptop, &look.id).desks.len(), 0);
    assert_eq!(air.looks_started(), started);
}

/// A look that holds all the rows it may show ends: nothing more would be
/// shown, so nothing more is heard. Its rows stay.
#[tokio::test]
async fn a_look_ends_when_its_rows_are_full() {
    let air = Air::new();
    let laptop = desk("clementine", "Clementine").await;
    laptop.remote.use_network(air.network());
    for key in 1..=found::ROWS_MAX {
        let key = u8::try_from(key).unwrap();
        air.say(heard_at("127.0.0.1", key, &format!("Desk {key}")));
    }
    let look = laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    // The daemon is dropped first, then the look says it stopped: waited
    // for together, never one read as the other.
    until("the full look ended", || {
        air.looks_started() == 1 && air.looks() == 0 && !read(&laptop, &look.id).listening
    })
    .await;
    let ended = read(&laptop, &look.id);
    assert_eq!(ended.desks.len(), found::ROWS_MAX);
    // One fewer, and it still listens.
    let air = Air::new();
    laptop.remote.use_network(air.network());
    for key in 1..found::ROWS_MAX {
        let key = u8::try_from(key).unwrap();
        air.say(heard_at("127.0.0.1", key, &format!("Desk {key}")));
    }
    let look = laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    until("seven rows", || {
        read(&laptop, &look.id).desks.len() == found::ROWS_MAX - 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(read(&laptop, &look.id).listening);
    assert_eq!(air.looks(), 1);
}

/// A look whose library keeps more than [`found::KEPT_MAX`] records, or
/// cannot say how many, ends, and drops its daemon. Its rows stay.
#[tokio::test]
async fn a_look_ends_when_it_has_heard_too_much() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    invite_here(&grizzly);
    air.set_kept(Some(found::KEPT_MAX));
    let look = laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    until("a row is found", || {
        !read(&laptop, &look.id).desks.is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(read(&laptop, &look.id).listening, "at the bound it listens");
    assert_eq!(air.looks(), 1);
    air.set_kept(Some(found::KEPT_MAX + 1));
    until("past it, the look ended", || {
        air.looks() == 0 && !read(&laptop, &look.id).listening
    })
    .await;
    let ended = read(&laptop, &look.id);
    assert_eq!(ended.desks.len(), 1);
    // A library that cannot say ends a look too.
    air.set_kept(None);
    let look = laptop
        .remote
        .discover(None, false, CancellationToken::new())
        .unwrap();
    until("unreadable, the look ended", || {
        air.looks_started() == 2 && air.looks() == 0 && !read(&laptop, &look.id).listening
    })
    .await;
}

#[tokio::test]
async fn stale_nearby_done_or_cancel_cannot_settle_the_next_claim() {
    let air = Air::new();
    let (laptop, first) = two(&air).await;
    let there = first.remote.status_desktop_id();
    let (id, _) = invite_here(&first);
    let row = found_by(&laptop).await.remove(0);
    let old = laptop.remote.link_found(row).await.unwrap();
    // The page with the first code stays open after the pending link lapses.
    laptop.remote.sweep_unconfirmed(now() + 6 * 60_000 + 1);
    first.remote.confirm(&id, false, None).unwrap();
    let second = desk("sam", "Sam").await;
    second.remote.use_network(air.network());
    lock(&second.remote.state)
        .saved
        .desktop_id
        .clone_from(&there);
    let (id, _) = invite_here(&second);
    let row = found_by(&laptop).await.remove(0);
    assert_ne!(old.key, row.key);
    let new = laptop.remote.link_found(row).await.unwrap();
    assert_eq!(new.desk_id, there);
    second.remote.confirm(&id, true, Some(&new.code)).unwrap();
    until("second desk took its own code", || {
        laptop.remote.found_was_taken(&there, &new.claim_id)
    })
    .await;
    let agents = laptop.remote.agents().unwrap();
    let parts = crate::wire::Parts {
        remote: Arc::downgrade(&laptop.remote),
        ..agents.parts.clone()
    };
    let settle = |key: &str, claim: &str, yes: Option<bool>| {
        let cmd = serde_json::from_value(json!({"cmd":"desks.link_settle","params":{
            "deskId":there,"key":key,"claimId":claim,"yes":yes
        }}))
        .unwrap();
        crate::wire::commands::run(cmd, &agents.log, &agents.room, &parts)
    };
    let waiting = record(&laptop, &second).unwrap();
    for (pin, claim) in [
        (&old.key, &old.claim_id),
        (&new.key, &old.claim_id),
        (&old.key, &new.claim_id),
    ] {
        for yes in [Some(true), Some(false), None] {
            assert_eq!(
                settle(pin, claim, yes).await,
                Err("That pairing changed. Choose the nearby desk again.".into())
            );
            assert_eq!(record(&laptop, &second).as_ref(), Some(&waiting));
            assert!(!laptop.room.links().is_open(&there));
            assert!(!knows(&laptop, "Sam"));
        }
    }
    assert_eq!(
        settle(&new.key, &new.claim_id, None).await.unwrap(),
        json!({"taken":true})
    );
    settle(&new.key, &new.claim_id, Some(true)).await.unwrap();
    until("only the new claim opened", || {
        knows(&laptop, "Sam") && knows(&second, "Clementine")
    })
    .await;
}

#[tokio::test]
async fn a_nearby_cancel_rechecks_the_claim_after_goodbye() {
    let air = Air::new();
    let (laptop, grizzly) = two(&air).await;
    let (id, _) = invite_here(&grizzly);
    let row = found_by(&laptop).await.remove(0);
    let shown = laptop.remote.link_found(row).await.unwrap();
    let there = &shown.desk_id;
    grizzly
        .remote
        .confirm(&id, true, Some(&shown.code))
        .unwrap();
    until("grizzly took the code", || {
        laptop.remote.found_was_taken(there, &shown.claim_id)
    })
    .await;
    let old = record(&laptop, &grizzly).unwrap();
    let cancel = laptop
        .remote
        .link_settle(there, &shown.key, &shown.claim_id, Some(false));
    tokio::pin!(cancel);
    assert!(futures_util::poll!(&mut cancel).is_pending());

    // A fresh claim, even under the same key, took its place during goodbye.
    let mut next = old.clone();
    next.found_claim = Some("next".into());
    crate::linked::save(&laptop.log, &next).unwrap();
    laptop.remote.found_taken(&old);
    assert!(!laptop.remote.found_was_taken(there, "next"));
    laptop.remote.found_taken(&next);
    assert_eq!(
        cancel.await,
        Err("That pairing changed. Choose the nearby desk again.".into())
    );
    assert_eq!(record(&laptop, &grizzly), Some(next));
    assert!(laptop.remote.found_was_taken(there, "next"));
    assert!(!laptop.room.links().is_open(there));
}
