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
    let bundle = |members| home.remote.space_phone(space.id.clone(), "local", members);
    assert!(bundle(vec![member.clone()]).is_err(), "no owner pin");
    let registry = home.root.path().join("desks.json");
    let pin = |key: &str| {
        let entry = json!({"deskId": id, "name":"Server", "url": server.endpoint(), "deskKey":key});
        fs::write(&registry, serde_json::to_vec(&vec![entry]).unwrap()).unwrap();
    };
    pin("different");
    assert!(bundle(vec![member.clone()]).is_err());
    pin(&invite.payload.desk_key);
    assert!(bundle(vec![member.clone(), member.clone()]).is_err());
    let mut duplicate = member.clone();
    duplicate.url.push_str("&k=ambiguous");
    assert!(bundle(vec![duplicate]).is_err());
    let qr = bundle(vec![member]).unwrap();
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
        json!({"id":space.id,"root":true,"members":[{"deskId":id,"url":invite.url}],"enrollment":{"root":root,"revision":root,"seq":0,"disabled":true}})
    );
    // Closing the page after a scan, before polling, must tell the UI
    // not to cancel the server invitation the phone just received.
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

async fn sync(home: &Harness, private: &[u8; 32]) -> Value {
    let mut socket = home.socket(private).await.unwrap();
    let hello = read(&mut socket).await;
    assert_eq!(hello["type"], "hello");
    assert!(
        hello["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "spacePhoneSync")
    );
    send(
        &mut socket,
        json!({"id":7,"cmd":"spaces.sync_phone","params":{}}),
    )
    .await;
    read(&mut socket).await
}

#[tokio::test]
async fn space_phone_sync_finds_later_owned_desks_but_not_another_space_or_a_second_hop() {
    let home = Harness::new().await;
    let space = crate::spaces::rename(&home.desk.log, "DFAM").unwrap();
    let mut qr = home
        .remote
        .space_phone(space.id.clone(), "local", vec![])
        .unwrap();
    let (private, _) = sealed::keypair().unwrap();
    let answer = sealed_network::claim(&home, &qr, &private).await.unwrap();
    assert_eq!(answer["spacePhone"]["root"], true);
    let empty = json!({"id":space.id,"members":[]});
    assert_eq!(sync(&home, &private).await["result"], empty);

    let other = Harness::new().await;
    crate::spaces::rename(&other.desk.log, "DFAM").unwrap();
    add_owner(&home, &other).await;
    let server = Harness::new().await;
    crate::spaces::join(&server.desk.log, &space).unwrap();
    assert_eq!(sync(&home, &private).await["result"], empty);
    add_owner(&home, &server).await;
    let response = sync(&home, &private).await;
    assert_eq!(response["ok"], true);
    assert_eq!(response["result"]["id"], space.id);
    let members = response["result"]["members"].as_array().unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0]["deskId"], server.remote.status_desktop_id());
    qr.url = members[0]["url"].as_str().unwrap().into();
    let admitted = sealed_network::claim(&server, &qr, &private).await.unwrap();
    assert_eq!(admitted["spacePhone"], empty);
    assert_eq!(sync(&server, &private).await["ok"], false);
    assert_eq!(sync(&home, &private).await["result"], empty);
    crate::spaces::leave(&home.desk.log, &space.id).unwrap();
    crate::spaces::rename(&home.desk.log, "DFAM").unwrap();
    assert_eq!(sync(&home, &private).await["ok"], false);
}

#[tokio::test]
async fn space_phone_sync_never_blocks_the_returning_phones_ping() {
    use tokio::time::{Duration, timeout};
    let home = Harness::new().await;
    let space = crate::spaces::rename(&home.desk.log, "DFAM").unwrap();
    let qr = home.remote.space_phone(space.id, "local", vec![]).unwrap();
    let (private, _) = sealed::keypair().unwrap();
    sealed_network::claim(&home, &qr, &private).await.unwrap();
    let server = Harness::new().await;
    add_owner(&home, &server).await;
    // Accept the dial but never answer it. Wait for that dial before the ping
    // so the test cannot pass just because the phone didn't start its sync.
    let stalled = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut peers = crate::remote::relay::paired(home.root.path());
    peers[0].url = format!("https://{}", stalled.local_addr().unwrap());
    fs::write(
        home.root.path().join("desks.json"),
        serde_json::to_vec(&peers).unwrap(),
    )
    .unwrap();
    let mut socket = home.socket(&private).await.unwrap();
    assert_eq!(read(&mut socket).await["type"], "hello");
    send(
        &mut socket,
        json!({"id":7,"cmd":"spaces.sync_phone","params":{}}),
    )
    .await;
    let _held = timeout(Duration::from_secs(2), stalled.accept())
        .await
        .unwrap()
        .unwrap();
    send(&mut socket, json!({"id":8,"cmd":"ping","params":{}})).await;
    let reply = timeout(Duration::from_secs(1), read(&mut socket))
        .await
        .unwrap();
    assert_eq!(reply["id"], 8);
    assert_eq!(reply["ok"], true);
}

#[tokio::test]
async fn space_phone_sync_is_not_granted_to_an_ordinary_owner_phone() {
    let home = Harness::new().await;
    crate::spaces::rename(&home.desk.log, "DFAM").unwrap();
    let qr = home
        .remote
        .pairing_as(DeviceRole::Owner, Some(crate::contract::PairKind::Phone))
        .unwrap();
    let (private, _) = sealed::keypair().unwrap();
    sealed_network::claim(&home, &qr, &private).await.unwrap();
    assert_eq!(sync(&home, &private).await["ok"], false);
}

/// Security review of the diff, P1 on the desk: a desk the Space's member
/// list holds removed is offered to no phone, by a sync or in a scan,
/// though this computer's window is still paired with it.
#[tokio::test]
async fn a_desk_removed_from_the_space_is_left_out_of_a_phones_sync_and_of_a_scan() {
    let home = Harness::new().await;
    let space = crate::spaces::rename(&home.desk.log, "DFAM").unwrap();
    let qr = home
        .remote
        .space_phone(space.id.clone(), "local", vec![])
        .unwrap();
    let (private, _) = sealed::keypair().unwrap();
    sealed_network::claim(&home, &qr, &private).await.unwrap();
    // A server the window operates, added to the Space's list.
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
    let listed = sync(&home, &private).await;
    let members = listed["result"]["members"].as_array().unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0]["deskId"], server_id);
    let offered: crate::contract::SpacePhoneMember =
        serde_json::from_value(members[0].clone()).unwrap();

    home.remote
        .space_remove(&server_id, None, false, false)
        .unwrap();
    assert_eq!(crate::remote::relay::paired(home.root.path()).len(), 1);
    let empty = json!({"id": space.id, "members": []});
    assert_eq!(sync(&home, &private).await["result"], empty);
    // A scan the window built with that desk's invitation carries none.
    let scan = home
        .remote
        .space_phone(space.id.clone(), "local", vec![offered])
        .unwrap();
    let (second, _) = sealed::keypair().unwrap();
    let answer = sealed_network::claim(&home, &scan, &second).await.unwrap();
    assert_eq!(answer["spacePhone"]["members"], json!([]));
}
