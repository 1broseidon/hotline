use super::*;
use crate::contract::SpacePhoneMember;

#[tokio::test]
async fn space_phone_one_scan_delivers_single_use_owner_grants_only_inside_the_sealed_reply() {
    let home = Harness::new().await;
    let server = Harness::new().await;
    let space = crate::spaces::rename(&home.desk.log, "Personal").unwrap();
    let id = server.remote.status_desktop_id();
    let issue = || server.remote.space_phone(space.id.clone(), &id, vec![]);
    assert!(issue().is_err());
    crate::spaces::join(&server.desk.log, &space).unwrap();
    assert!(
        server
            .remote
            .space_phone(space.id.clone(), "wrong", vec![])
            .is_err()
    );
    let invite = issue().unwrap();
    let member = SpacePhoneMember {
        desk_id: id.clone(),
        url: invite.url.clone(),
    };
    // Legacy `members` sent by older windows are accepted and ignored.
    let qr = home
        .remote
        .space_phone(space.id.clone(), "local", vec![member])
        .unwrap();
    assert!(
        !serde_json::to_string(&qr)
            .unwrap()
            .contains(&invite.payload.secret)
    );
    let (private, _) = sealed::keypair().unwrap();
    let answer = sealed_network::claim(&home, &qr, &private).await.unwrap();
    assert_eq!(answer["role"], "owner");
    let members = home.remote.list().unwrap();
    let root = members.root();
    assert_eq!(
        answer["spacePhone"],
        json!({"id":space.id,"root":true,"members":[],"enrollment":{"root":root,"revision":root,"seq":0,"disabled":true}})
    );
    // Closing the page after a scan, before polling, still reports the paired device.
    let closed = home
        .remote
        .pairing(None, None, Some(qr.id.clone()), true)
        .unwrap();
    assert!(closed.get("pairedAt").is_some());
    assert!(home.remote.pairing_result(&qr.id).is_err());
    let peer = sealed_network::claim(&server, &invite, &private)
        .await
        .unwrap();
    assert_eq!(peer["deskId"], id);
    assert_eq!(peer["role"], "owner");
    assert_eq!(peer["spacePhone"], json!({"id":space.id,"members":[]}));
    assert!(
        sealed_network::claim(&server, &invite, &private)
            .await
            .is_none()
    );
    assert!(home.socket(&private).await.is_some());
    assert!(server.socket(&private).await.is_some());
}

#[tokio::test]
async fn space_phone_cannot_cross_into_an_identically_named_space_after_issue() {
    let h = Harness::new().await;
    let old = crate::spaces::rename(&h.desk.log, "Personal").unwrap();
    let make = || h.remote.space_phone(old.id.clone(), "local", vec![]);
    let qr = make().unwrap();
    crate::spaces::leave(&h.desk.log, &old.id).unwrap();
    let new = crate::spaces::rename(&h.desk.log, "Personal").unwrap();
    assert_ne!(old.id, new.id);
    assert!(make().is_err());
    let (private, _) = sealed::keypair().unwrap();
    assert!(sealed_network::claim(&h, &qr, &private).await.is_none());
    assert!(h.remote.pairing_result(&qr.id).unwrap().is_none());
    let plain = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let answer = sealed_network::claim(&h, &plain, &private).await.unwrap();
    assert!(answer.get("spacePhone").is_none());
}

#[tokio::test]
async fn space_phone_member_that_leaves_between_scan_and_claim_grants_nothing() {
    let h = Harness::new().await;
    let space = crate::spaces::rename(&h.desk.log, "Personal").unwrap();
    let peer = h.remote.status_desktop_id();
    let issue = || {
        h.remote
            .space_phone(space.id.clone(), &peer, vec![])
            .unwrap()
    };
    let cancelled = issue();
    h.remote.cancel_pairing(&cancelled.id).unwrap();
    let (private, _) = sealed::keypair().unwrap();
    assert!(
        sealed_network::claim(&h, &cancelled, &private)
            .await
            .is_none()
    );
    let qr = issue();
    crate::spaces::leave(&h.desk.log, &space.id).unwrap();
    crate::spaces::rename(&h.desk.log, "Work").unwrap();
    assert!(sealed_network::claim(&h, &qr, &private).await.is_none());
    assert!(h.remote.pairing_result(&qr.id).unwrap().is_none());
}

// Use actual owner pairings: a team link cannot be used to ask for a phone grant.
pub(super) async fn add_owner(home: &Harness, server: &Harness) {
    use crate::contract::PairKind;
    let qr = server
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    let invited = client::Client::new(home.store.clone())
        .claim(&qr.payload, "Studio")
        .await
        .unwrap();
    server.remote.confirm(&qr.id, true, None).unwrap();
    let client::Paired::Desk(peer) = invited.paired else {
        panic!("not a desktop pairing")
    };
    let mut peers = crate::remote::relay::paired(home.root.path());
    peers.push(peer);
    fs::write(
        home.root.path().join("desks.json"),
        serde_json::to_vec(&peers).unwrap(),
    )
    .unwrap();
}

/// A desk removed from the Space's member list is never bundled into a scan,
/// even if an older window sends its invitation URL.
#[tokio::test]
async fn a_desk_removed_from_the_space_is_left_out_of_a_scan() {
    let home = Harness::new().await;
    let space = crate::spaces::rename(&home.desk.log, "DFAM").unwrap();
    home.remote.found_members().unwrap();
    let server = Harness::new().await;
    crate::spaces::join(&server.desk.log, &space).unwrap();
    add_owner(&home, &server).await;
    let subject = server.remote.member_subject().unwrap();
    home.remote.admit_member(subject).unwrap();
    let list = crate::members::members(&home.desk.log, &crate::remote::members::verify)
        .unwrap()
        .unwrap();
    server
        .remote
        .join_members(list.root(), list.records())
        .unwrap();
    let server_id = server.remote.status_desktop_id();
    let invite = server
        .remote
        .space_phone(space.id.clone(), &server_id, vec![])
        .unwrap();
    home.remote
        .space_remove(&server_id, None, false, false)
        .unwrap();
    let offered = SpacePhoneMember {
        desk_id: server_id,
        url: invite.url,
    };
    let scan = home
        .remote
        .space_phone(space.id, "local", vec![offered])
        .unwrap();
    let (phone, _) = sealed::keypair().unwrap();
    let answer = sealed_network::claim(&home, &scan, &phone).await.unwrap();
    assert_eq!(answer["spacePhone"]["members"], json!([]));
}
