use super::*;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

fn params(invitation: &str) -> HashMap<String, String> {
    url::Url::parse(invitation)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

async fn claim(
    h: &Harness,
    invitation: &str,
    private: &[u8; 32],
    mut payload: Value,
) -> Option<Value> {
    let fields = params(invitation);
    assert_eq!(fields["u"], h.endpoint());
    let public = URL_SAFE_NO_PAD
        .decode(&fields["k"])
        .unwrap()
        .try_into()
        .unwrap();
    payload["secret"] = json!(fields["s"]);
    payload["name"] = json!("Phone");
    let (_, _, answer) = sealed_network::exchange(
        h,
        "/v2/pair",
        private,
        &public,
        payload.to_string().as_bytes(),
    )
    .await?;
    Some(serde_json::from_slice(&answer).unwrap())
}

#[tokio::test]
async fn only_the_local_space_qr_subscribes_a_phone_even_with_no_other_desks() {
    let h = Harness::new().await;
    let space = crate::spaces::rename(&h.desk.log, "Studio").unwrap();
    let desk = h.remote.status_desktop_id();
    let (private, _) = sealed::keypair().unwrap();
    for origin in ["local", &desk] {
        let qr = h
            .remote
            .space_phone(space.id.clone(), origin, vec![])
            .unwrap();
        let answer = sealed_network::claim(&h, &qr, &private).await.unwrap();
        let mut expected = json!({"id":space.id,"members":[]});
        let subscription = (origin == "local").then_some(space.id.as_str());
        if subscription.is_some() {
            expected["root"] = json!(true);
            let members = h.remote.list().unwrap();
            let root = members.root();
            expected["enrollment"] = json!({"root":root,"revision":root,"seq":0,"disabled":true});
        }
        assert_eq!(answer["spacePhone"], expected);
        let saved: Saved =
            serde_json::from_slice(&fs::read(h.root.path().join("remote.json")).unwrap()).unwrap();
        assert_eq!(saved.grants.len(), 1);
        assert_eq!(saved.grants[0].space_phone_root.as_deref(), subscription);
        assert!(
            !serde_json::to_string(&h.remote.devices())
                .unwrap()
                .contains(&space.id)
        );
    }
}

#[tokio::test]
async fn a_member_admits_only_the_named_phone_once_and_leaves_the_manual_qr_open() {
    let h = Harness::new().await;
    let space = crate::spaces::rename(&h.desk.log, "Studio").unwrap();
    let desk = h.remote.status_desktop_id();
    let (private, public) = sealed::keypair().unwrap();
    let key = URL_SAFE_NO_PAD.encode(public);
    let issue = || h.remote.space_admission(&space.id, &desk, &key);
    let manual = h.remote.pairing_v2(DeviceRole::Companion).unwrap();
    let url = issue().unwrap();
    assert_eq!(url, issue().unwrap());
    let fields = params(&url);
    assert_eq!(fields["r"], "owner");
    assert!(fields["e"].parse::<i64>().unwrap() <= now() + 120_000);
    assert!(!url.contains(&key));
    let (other, _) = sealed::keypair().unwrap();
    assert!(claim(&h, &url, &other, json!({})).await.is_none());
    for extra in [
        json!({"kind":"desktop"}),
        json!({"purpose":"relay"}),
        json!({"purpose":"link"}),
    ] {
        assert_eq!(
            claim(&h, &url, &private, extra).await.unwrap(),
            json!({"refused":"phone"})
        );
    }
    assert!(h.remote.devices().is_empty());
    let (first, second) = tokio::join!(
        claim(&h, &url, &private, json!({})),
        claim(&h, &url, &private, json!({}))
    );
    assert_ne!(first.is_some(), second.is_some());
    let answer = first.or(second).unwrap();
    assert_eq!(answer["deskId"], desk);
    assert_eq!(answer["role"], "owner");
    assert_eq!(answer["spacePhone"], json!({"id":space.id,"members":[]}));
    assert!(issue().is_err());
    assert!(claim(&h, &url, &private, json!({})).await.is_none());
    let devices = h.remote.devices();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].kind, Some(PairKind::Phone));
    assert!(h.socket(&private).await.is_some());
    let file = fs::read_to_string(h.root.path().join("remote.json")).unwrap();
    assert!(!file.contains(&fields["s"]));
    assert!(!file.contains(&space.id));
    assert!(h.remote.pairing_result(&manual.id).unwrap().is_none());
    let answer = sealed_network::claim(&h, &manual, &other).await.unwrap();
    assert_eq!(answer["role"], "companion");
}

#[tokio::test]
async fn member_checks_the_key_desk_and_space_at_issue_and_membership_again_at_claim() {
    let h = Harness::new().await;
    let space = crate::spaces::rename(&h.desk.log, "Studio").unwrap();
    let desk = h.remote.status_desktop_id();
    let (private, public) = sealed::keypair().unwrap();
    let key = URL_SAFE_NO_PAD.encode(public);
    let issue = |desk: &str, key: &str| h.remote.space_admission(&space.id, desk, key);
    assert!(issue("local", &key).is_err());
    assert!(issue("other", &key).is_err());
    assert!(h.remote.space_admission("different", &desk, &key).is_err());
    let mut alias = public;
    alias[31] |= 0x80;
    for invalid in [
        "!".repeat(43),
        format!("{key}="),
        URL_SAFE_NO_PAD.encode([0; 32]),
        URL_SAFE_NO_PAD.encode(alias),
        URL_SAFE_NO_PAD.encode(h.remote.noise_keys().unwrap().1),
    ] {
        assert!(issue(&desk, &invalid).is_err());
    }
    assert!(!h.remote.pairing_open());
    let url = issue(&desk, &key).unwrap();
    crate::spaces::leave(&h.desk.log, &space.id).unwrap();
    crate::spaces::rename(&h.desk.log, "Studio").unwrap();
    assert!(issue(&desk, &key).is_err());
    assert!(claim(&h, &url, &private, json!({})).await.is_none());
    assert!(h.remote.devices().is_empty());
}

#[tokio::test]
async fn a_lost_answer_restores_the_same_invitation_but_expiry_and_disable_end_it() {
    let h = Harness::new().await;
    let space = crate::spaces::rename(&h.desk.log, "Studio").unwrap();
    let desk = h.remote.status_desktop_id();
    let (_, public) = sealed::keypair().unwrap();
    let key = URL_SAFE_NO_PAD.encode(public);
    let issue = || h.remote.space_admission(&space.id, &desk, &key).unwrap();
    let url = issue();
    let payload = json!({"name":"Phone","secret":params(&url)["s"]}).to_string();
    let attempt = || h.remote.claim_v2(&public, payload.as_bytes(), None);
    let v2::Claimed::Granted(_, undo) = attempt().unwrap() else {
        panic!("missing grant")
    };
    assert!(!h.remote.pairing_open());
    h.remote.unclaim_v2(undo);
    assert!(h.remote.devices().is_empty());
    assert_eq!(issue(), url);
    lock(&h.remote.state).space_admissions[0].window.expires_at = now();
    assert!(!h.remote.pairing_open());
    assert!(attempt().is_err());
    let next = issue();
    assert_ne!(next, url);
    h.remote.configure(false, network::ALL).await.unwrap();
    assert!(h.remote.space_admission(&space.id, &desk, &key).is_err());
    h.remote.configure(true, network::ALL).await.unwrap();
    assert!(!h.remote.pairing_open());
    assert_ne!(issue(), next);
}

#[tokio::test]
async fn a_manual_companion_grant_wins_and_revocation_survives_restart() {
    let h = Harness::new().await;
    let space = crate::spaces::rename(&h.desk.log, "Studio").unwrap();
    let desk = h.remote.status_desktop_id();
    let (private, public) = sealed::keypair().unwrap();
    let key = URL_SAFE_NO_PAD.encode(public);
    let issue = |remote: &Remote| remote.space_admission(&space.id, &desk, &key);
    let url = issue(&h.remote).unwrap();
    let manual = h.remote.pairing_v2(DeviceRole::Companion).unwrap();
    sealed_network::claim(&h, &manual, &private).await.unwrap();
    let companion = h.remote.authenticate_v2(&public).unwrap();
    assert!(issue(&h.remote).is_err());
    assert!(claim(&h, &url, &private, json!({})).await.is_none());
    assert_eq!(h.remote.devices()[0].role, DeviceRole::Companion);
    assert!(!companion.cancel.is_cancelled());
    h.remote.revoke(&companion.id).unwrap();
    assert!(issue(&h.remote).is_err());
    assert!(claim(&h, &url, &private, json!({})).await.is_none());
    h.remote.configure(false, network::ALL).await.unwrap();
    let reopened = h.reopen(h.store.clone());
    reopened.configure(true, network::ALL).await.unwrap();
    assert!(issue(&reopened).is_err());
    let manual = reopened.pairing_v2(DeviceRole::Owner).unwrap();
    let payload = json!({"name":"Phone","secret":manual.payload.secret}).to_string();
    assert!(matches!(
        reopened.claim_v2(&public, payload.as_bytes(), None),
        Ok(v2::Claimed::Granted(DeviceRole::Owner, _))
    ));
    reopened.configure(false, network::ALL).await.unwrap();
}

#[tokio::test]
async fn admission_cannot_displace_a_pending_or_confirmed_desktop() {
    let h = Harness::new().await;
    let space = crate::spaces::rename(&h.desk.log, "Studio").unwrap();
    let desk = h.remote.status_desktop_id();
    let (private, public) = sealed::keypair().unwrap();
    let key = URL_SAFE_NO_PAD.encode(public);
    let issue = || h.remote.space_admission(&space.id, &desk, &key);
    let url = issue().unwrap();
    let desktop = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    let payload =
        json!({"secret":desktop.payload.secret,"name":"Mac","kind":"desktop"}).to_string();
    let (_, pin) = h.remote.noise_keys().unwrap();
    sealed_network::exchange(&h, "/v2/pair", &private, &pin, payload.as_bytes())
        .await
        .unwrap();
    assert!(h.remote.unconfirmed_key(&public));
    assert!(issue().is_err());
    assert!(claim(&h, &url, &private, json!({})).await.is_none());
    let (phone, other) = sealed::keypair().unwrap();
    let pending = h
        .remote
        .space_admission(&space.id, &desk, &URL_SAFE_NO_PAD.encode(other))
        .unwrap();
    h.remote.confirm(&desktop.id, true, None).unwrap();
    let owner = &h.remote.devices()[0];
    assert_eq!(owner.kind, Some(PairKind::Desktop));
    assert!(issue().is_err());
    assert!(h.remote.pairing_open());
    h.remote.revoke(&owner.id).unwrap();
    assert!(!h.remote.pairing_open());
    assert!(claim(&h, &pending, &phone, json!({})).await.is_none());
}

#[tokio::test]
async fn outstanding_invitations_are_bounded_and_do_not_reserve_device_slots() {
    let h = Harness::new().await;
    let space = crate::spaces::rename(&h.desk.log, "Studio").unwrap();
    let desk = h.remote.status_desktop_id();
    let issue = |key| {
        h.remote
            .space_admission(&space.id, &desk, &URL_SAFE_NO_PAD.encode(key))
    };
    let (private, public) = sealed::keypair().unwrap();
    let url = issue(public).unwrap();
    for _ in 1..16 {
        issue(sealed::keypair().unwrap().1).unwrap();
    }
    assert!(issue(sealed::keypair().unwrap().1).is_err());
    assert_eq!(issue(public).unwrap(), url);
    for _ in 0..16 {
        h.pair().await;
    }
    assert!(issue(public).is_err());
    assert!(claim(&h, &url, &private, json!({})).await.is_none());
    assert_eq!(h.remote.devices().len(), 16);
}
