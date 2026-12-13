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
    assert_eq!(
        answer["spacePhone"],
        json!({"id":space.id,"members":[{"deskId":id,"url":invite.url}]})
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
