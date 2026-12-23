//! An invitation's kind (task-606 A.1-A.3, A.5): chosen when it is made and
//! kept on the grant, never taken from the claim; a desktop's claim waits on
//! the person's yes behind the code both screens show.
use super::*;
use crate::contract::PairKind;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// A claim of `pairing` under `private`, with `extra` fields beside the
/// secret and the name: the desk's sealed answer, and the code it shows.
async fn claim(pairing: &SealedPairing, private: &[u8; 32], extra: Value) -> (Value, String) {
    let mut body = json!({"secret": pairing.payload.secret, "name": "Studio"});
    for (field, value) in extra.as_object().unwrap() {
        body[field] = value.clone();
    }
    let (reply, code) = client::claim_as(&pairing.payload, private, &body)
        .await
        .unwrap();
    (serde_json::from_slice(&reply).unwrap(), code)
}

fn link_fields() -> Value {
    json!({"purpose": "link", "deskId": Uuid::new_v4().to_string(), "endpoints": {"url": "https://192.0.2.7:8788"}})
}

/// What `/v2` answers `private` with: empty when it seats it.
async fn door(h: &Harness, private: &[u8; 32]) -> Vec<u8> {
    let (_, public) = h.remote.noise_keys().unwrap();
    let (_, _, answer) = sealed_network::exchange(h, "/v2", private, &public, &[])
        .await
        .unwrap();
    answer
}

#[tokio::test]
async fn desktop_invitation_refuses_a_claim_without_the_kind() {
    let h = Harness::new().await;
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    let (private, _) = sealed::keypair().unwrap();
    // As a 0.52 desktop claims it, and with every other word.
    for extra in [
        json!({}),
        json!({"kind": "phone"}),
        json!({"purpose": "relay"}),
        link_fields(),
    ] {
        let (reply, _) = claim(&pairing, &private, extra.clone()).await;
        assert_eq!(reply, json!({"refused": "desktop"}), "{extra}");
    }
    assert!(h.remote.devices().is_empty());
    // The window is still open: the desktop's own claim is taken.
    let (reply, _) = claim(&pairing, &private, json!({"kind": "desktop"})).await;
    assert_eq!(reply["role"], "owner", "{reply}");
}

#[tokio::test]
async fn phone_invitation_refuses_a_desktop_claim_and_a_link_claim() {
    let h = Harness::new().await;
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Phone))
        .unwrap();
    let (private, _) = sealed::keypair().unwrap();
    for extra in [json!({"kind": "desktop"}), link_fields()] {
        let (reply, _) = claim(&pairing, &private, extra.clone()).await;
        assert_eq!(reply, json!({"refused": "phone"}), "{extra}");
    }
    assert!(h.remote.devices().is_empty());
    assert!(
        crate::linked::records(&h.desk.log).is_empty(),
        "a link claim on a phone invitation writes no link"
    );
    let (reply, _) = claim(&pairing, &private, json!({})).await;
    assert_eq!(reply["role"], "owner", "{reply}");
    // The desktop client refuses a phone's invitation before it is spent.
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Phone))
        .unwrap();
    let refused = client::Client::new(h.store.clone())
        .claim(&pairing.payload, "Studio")
        .await
        .err();
    assert_eq!(refused.as_deref(), Some(client::PHONE_INVITATION));
    assert!(h.remote.pairing_open());
}

#[tokio::test]
async fn link_invitation_refuses_a_device_claim_and_makes_no_grant() {
    let h = Harness::new().await;
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desk))
        .unwrap();
    let (private, _) = sealed::keypair().unwrap();
    for extra in [
        json!({}),
        json!({"kind": "desktop"}),
        json!({"purpose": "relay"}),
        json!({"purpose": "link", "kind": "desktop", "deskId": Uuid::new_v4().to_string()}),
    ] {
        let (reply, _) = claim(&pairing, &private, extra.clone()).await;
        assert_eq!(reply, json!({"refused": "link"}), "{extra}");
    }
    // Claimed as a link, it makes a link record and no grant: the claimant's
    // key opens no device door.
    let (reply, _) = claim(&pairing, &private, link_fields()).await;
    assert!(reply["deskId"].is_string(), "{reply}");
    h.remote.confirm(&pairing.id, true, None).unwrap();
    assert!(h.remote.devices().is_empty());
    assert_eq!(crate::linked::records(&h.desk.log).len(), 1);
    assert_eq!(door(&h, &private).await, sealed::DEVICE_REJECTED);
}

#[tokio::test]
async fn kind_on_the_grant_is_the_windows_not_the_claims() {
    let h = Harness::new().await;
    let kind_of = |h: &Harness, public: &[u8; 32]| {
        let public = URL_SAFE_NO_PAD.encode(public);
        h.remote
            .devices()
            .into_iter()
            .find(|device| device.public_key.as_deref() == Some(public.as_str()))
            .unwrap()
            .kind
    };
    // A phone window: the claim says nothing, the grant is a phone's.
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Phone))
        .unwrap();
    let (phone, phone_public) = sealed::keypair().unwrap();
    claim(&pairing, &phone, json!({})).await;
    assert_eq!(kind_of(&h, &phone_public), Some(PairKind::Phone));
    // A window from before kinds: none, whatever claimed it.
    let pairing = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let (old, old_public) = sealed::keypair().unwrap();
    claim(&pairing, &old, json!({})).await;
    assert_eq!(kind_of(&h, &old_public), None);
    // A desktop window: the desktop's, once confirmed.
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    let (desktop, desktop_public) = sealed::keypair().unwrap();
    claim(&pairing, &desktop, json!({"kind": "desktop"})).await;
    h.remote.confirm(&pairing.id, true, None).unwrap();
    assert_eq!(kind_of(&h, &desktop_public), Some(PairKind::Desktop));
    // A companion window with a kind keeps its role: the kind names the
    // seat of an owner only.
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Companion, Some(PairKind::Phone))
        .unwrap();
    let (companion, _) = sealed::keypair().unwrap();
    let (reply, _) = claim(&pairing, &companion, json!({})).await;
    assert_eq!(reply["role"], "companion");
}

#[tokio::test]
async fn desktop_and_link_invitations_carry_no_qr() {
    let h = Harness::new().await;
    for kind in [PairKind::Desktop, PairKind::Desk] {
        let pairing = h.remote.pairing_as(DeviceRole::Owner, Some(kind)).unwrap();
        assert!(pairing.qr_svg.is_empty(), "{kind:?}");
        assert!(pairing.url.is_empty(), "{kind:?}");
        let payload = PairingPayload::from_link(&pairing.link).unwrap();
        assert_eq!(payload.kind, Some(kind));
    }
    for kind in [None, Some(PairKind::Phone)] {
        let pairing = h.remote.pairing_as(DeviceRole::Owner, kind).unwrap();
        assert!(pairing.qr_svg.contains("<svg"), "{kind:?}");
        assert!(pairing.url.starts_with("hotline://pair?"), "{kind:?}");
    }
    // Nor is either made for a relay, nor a desktop for less than an owner.
    assert!(
        h.remote
            .pairing_as(DeviceRole::Relay, Some(PairKind::Desktop))
            .is_err()
    );
    assert!(
        h.remote
            .pairing_as(DeviceRole::Companion, Some(PairKind::Desktop))
            .is_err()
    );
}

/// The owner's ruling (task-606, version floor): a window or phone from
/// before 0.53, under a pairing from before kinds, is seated on a 0.53 desk
/// as before and keeps what it did in 0.52; it gets nothing new.
#[tokio::test]
async fn grant_from_before_kinds_keeps_what_it_had_and_gets_nothing_new() {
    let h = Harness::new().await;
    let pairing = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let (private, _) = sealed::keypair().unwrap();
    // Claimed as a 0.52 desktop claims: the secret and a name, nothing more.
    claim(&pairing, &private, json!({})).await;
    // As a 0.52 desk wrote it: no kind at all.
    let saved = fs::read_to_string(h.root.path().join("remote.json")).unwrap();
    assert!(!saved.contains("\"kind\""), "{saved}");
    let mut socket = h.socket(&private).await.unwrap();
    let hello = read(&mut socket).await;
    // Seated as an owner, its hello says what it keeps, and the generation
    // an older window reads past.
    assert_eq!(hello["type"], "hello", "{hello}");
    assert_eq!(
        hello["generation"],
        crate::remote::floor::GENERATION,
        "{hello}"
    );
    let capabilities: Vec<&str> = hello["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(capabilities.contains(&"agentSwitch"), "{hello}");
    assert!(capabilities.contains(&"deskLinks"), "{hello}");
    assert!(!capabilities.contains(&"deskInvitations"), "{hello}");
    // Linking over this seat is 0.52's, and is not refused by the seat: it
    // gets as far as the desk it names.
    send(
        &mut socket,
        json!({"id": 1, "cmd": "desks.link", "params": {"deskId": "grizzly","key":"a-key", "expected": {"local":null,"peer":null}}}),
    )
    .await;
    let linked = read(&mut socket).await;
    assert_eq!(linked["ok"], false, "{linked}");
    assert_eq!(
        linked["error"], "Connect to that desk first, then link with it.",
        "{linked}"
    );
    // So is a link's rename.
    send(
        &mut socket,
        json!({"id": 2, "cmd": "desks.rename", "params": {"deskId": "grizzly","key":"a-key", "name": "Grizzly"}}),
    )
    .await;
    let renamed = read(&mut socket).await;
    assert_ne!(renamed["error"], "Desk only, or pair again.", "{renamed}");
    // A desktop invitation is new in 0.53, and is refused in a few words.
    send(
        &mut socket,
        json!({"id": 3, "cmd": "remote.pairing", "params": {"kind": "desktop", "role": "owner"}}),
    )
    .await;
    let refused = read(&mut socket).await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"], "Desk only, or pair again.", "{refused}");
    // A phone's invitation, as 0.52 made one, stands.
    send(
        &mut socket,
        json!({"id": 4, "cmd": "remote.pairing", "params": {"role": "companion"}}),
    )
    .await;
    assert_eq!(read(&mut socket).await["ok"], true);

    // A phone from before kinds, claiming its QR as it always has, is seated
    // as a companion, told the same generation, and asked nothing of it.
    let pairing = h.remote.pairing_v2(DeviceRole::Companion).unwrap();
    let (phone, _) = sealed::keypair().unwrap();
    claim(&pairing, &phone, json!({})).await;
    let mut socket = h.socket(&phone).await.unwrap();
    let hello = read(&mut socket).await;
    assert_eq!(hello["type"], "hello", "{hello}");
    assert_eq!(
        hello["generation"],
        crate::remote::floor::GENERATION,
        "{hello}"
    );
    send(&mut socket, json!({"id": 1, "cmd": "ping", "params": {}})).await;
    assert_eq!(read(&mut socket).await["ok"], true);
}

/// What the seat on `socket` is told when it opens an invitation with no
/// kind, as a phone's or a 0.52 window's Settings asks for one.
async fn invitation_over(socket: &mut PhoneSocket, id: u64) -> PairingPayload {
    send(
        socket,
        json!({"id": id, "cmd": "remote.pairing", "params": {}}),
    )
    .await;
    let made = read(socket).await;
    assert_eq!(made["ok"], true, "{made}");
    serde_json::from_value(made["result"]["payload"].clone()).unwrap()
}

/// Claims `payload` under `private` as a 0.52 window or a phone claims: the
/// secret and a name, nothing more.
async fn claim_as_before_kinds(payload: &PairingPayload, private: &[u8; 32]) {
    let body = json!({"secret": payload.secret, "name": "Minted"});
    client::claim_as(payload, private, &body).await.unwrap();
}

/// The hello's capabilities on a fresh socket for `private`.
async fn seated_with(h: &Harness, private: &[u8; 32]) -> (PhoneSocket, Vec<String>) {
    let mut socket = h.socket(private).await.expect("seated");
    let hello = read(&mut socket).await;
    assert_eq!(hello["type"], "hello", "{hello}");
    let capabilities = hello["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    (socket, capabilities)
}

/// Security review R1 (task-606, version floor): a phone owner that opens an
/// invitation with no kind and claims it under a key of its own is given a
/// phone's grant again, never the wider seat of a grant from before kinds.
#[tokio::test]
async fn an_owner_phone_cannot_mint_a_grant_wider_than_its_own() {
    let h = Harness::new().await;
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Phone))
        .unwrap();
    let (phone, _) = sealed::keypair().unwrap();
    claim(&pairing, &phone, json!({})).await;
    let (mut socket, capabilities) = seated_with(&h, &phone).await;
    assert!(!capabilities.iter().any(|name| name == "deskLinks"));

    let invitation = invitation_over(&mut socket, 1).await;
    assert_eq!(invitation.kind, Some(PairKind::Phone));
    let (minted, _) = sealed::keypair().unwrap();
    claim_as_before_kinds(&invitation, &minted).await;
    let devices = h.remote.devices();
    assert_eq!(devices.len(), 2);
    assert!(
        devices
            .iter()
            .all(|device| device.kind == Some(PairKind::Phone)),
        "{:?}",
        devices.iter().map(|device| device.kind).collect::<Vec<_>>()
    );
    let (mut minted, capabilities) = seated_with(&h, &minted).await;
    assert!(
        !capabilities.iter().any(|name| name == "deskLinks"),
        "{capabilities:?}"
    );
    assert!(
        !capabilities.iter().any(|name| name == "deskInvitations"),
        "{capabilities:?}"
    );
    for (n, cmd, params) in [
        (
            1,
            "desks.link",
            json!({"deskId": "grizzly","key":"a-key", "expected": {"local":null,"peer":null}}),
        ),
        (
            2,
            "desks.rename",
            json!({"deskId": "grizzly","key":"a-key", "name": "Grizzly"}),
        ),
        (
            3,
            "desks.unlink",
            json!({"deskId": "grizzly","key":"a-key"}),
        ),
    ] {
        send(&mut minted, json!({"id": n, "cmd": cmd, "params": params})).await;
        let refused = read(&mut minted).await;
        assert_eq!(refused["ok"], false, "{cmd}: {refused}");
        assert_eq!(refused["error"], "Do this at a desk.", "{cmd}: {refused}");
    }
}

/// A phone that opened the sign-in page comes back on a new connection: the
/// sign-in it started is still its own there, and no other phone's.
#[tokio::test]
async fn an_agents_sign_in_is_its_phones_on_any_connection_and_no_other_phones() {
    let h = Harness::new().await;
    let mut phones = Vec::new();
    for _ in 0..2 {
        let pairing = h
            .remote
            .pairing_as(DeviceRole::Owner, Some(PairKind::Phone))
            .unwrap();
        let (phone, _) = sealed::keypair().unwrap();
        claim(&pairing, &phone, json!({})).await;
        phones.push(phone);
    }
    let first = seated_with(&h, &phones[0]).await;
    // Stands for one this phone started on that connection.
    lock(&h.remote.signing_in)
        .values()
        .next()
        .expect("a phone that connects has its sign-ins kept")
        .lock()
        .unwrap()
        .insert("codex-acp".into(), "started".into());
    drop(first);
    for (phone, said) in [
        (&phones[0], "That sign-in is no longer available."),
        (&phones[1], "That sign-in belongs to another connection."),
    ] {
        let (mut socket, _) = seated_with(&h, phone).await;
        send(
            &mut socket,
            json!({"id": 1, "cmd": "backend.auth.poll", "params": {"backendId": "codex-acp", "id": "started"}}),
        )
        .await;
        let answered = read(&mut socket).await;
        assert_eq!(answered["error"], said, "{answered}");
    }
}

/// The desk's own invitation with no kind (`hotline pair --link`, `--json`)
/// is still the one a window from before 0.53 pastes, and seats it with
/// every command an owner had in 0.52 (task-606, version floor, review R1).
#[tokio::test]
async fn the_desks_own_invitation_with_no_kind_still_gives_a_0_52_window_its_0_52_set() {
    let h = Harness::new().await;
    // What the desk's own seat runs for `remote.pairing` with no kind: it
    // is stamped nothing (`wire/tests/kinds.rs`,
    // `a_remote_seats_invitation_with_no_kind_is_a_phones`).
    let made = h.remote.pairing(None, None, None, false).unwrap();
    let invitation: PairingPayload = serde_json::from_value(made["payload"].clone()).unwrap();
    assert_eq!(invitation.kind, None);
    assert!(
        PairingPayload::from_link(made["link"].as_str().unwrap())
            .unwrap()
            .kind
            .is_none()
    );
    let (window, _) = sealed::keypair().unwrap();
    claim_as_before_kinds(&invitation, &window).await;
    assert_eq!(h.remote.devices()[0].kind, None);
    let (mut socket, capabilities) = seated_with(&h, &window).await;
    assert!(
        capabilities.iter().any(|name| name == "deskLinks"),
        "{capabilities:?}"
    );
    assert!(
        !capabilities.iter().any(|name| name == "deskInvitations"),
        "{capabilities:?}"
    );
    // 0.52's link controls reach the desk they name: the seat refuses none.
    send(
        &mut socket,
        json!({"id": 1, "cmd": "desks.link", "params": {"deskId": "grizzly","key":"a-key", "expected": {"local":null,"peer":null}}}),
    )
    .await;
    let linked = read(&mut socket).await;
    assert_eq!(
        linked["error"], "Connect to that desk first, then link with it.",
        "{linked}"
    );
    // And what it makes itself, with no kind, is a phone's: it mints no
    // grant like its own.
    let made = invitation_over(&mut socket, 2).await;
    assert_eq!(made.kind, Some(PairKind::Phone));
}

#[tokio::test]
async fn pairing_again_with_a_desktop_invitation_sets_the_kind_in_place() {
    let h = Harness::new().await;
    let pairing = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let (private, _) = sealed::keypair().unwrap();
    claim(&pairing, &private, json!({})).await;
    assert_eq!(h.remote.devices()[0].kind, None);
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    claim(&pairing, &private, json!({"kind": "desktop"})).await;
    h.remote.confirm(&pairing.id, true, None).unwrap();
    // One device for the one key: the old pairing is gone, the new one a desktop's.
    let devices = h.remote.devices();
    assert_eq!(devices.len(), 1, "{:?}", devices.len());
    assert_eq!(devices[0].kind, Some(PairKind::Desktop));
    assert_eq!(door(&h, &private).await, Vec::<u8>::new(), "seated");
}

#[test]
fn client_sends_no_kind_for_an_invitation_without_one() {
    let payload = |kind, role| PairingPayload {
        version: 2,
        url: "https://192.0.2.1:8788".into(),
        desk_key: URL_SAFE_NO_PAD.encode([7u8; 32]),
        secret: URL_SAFE_NO_PAD.encode([9u8; 32]),
        role,
        expires_at: now() + 60_000,
        name: "Grizzly".into(),
        relay: None,
        public: None,
        kind,
        generation: Some(53),
    };
    let fields = |kind, role| {
        let body: Value =
            serde_json::from_str(&client::claim_body(&payload(kind, role), " Studio ")).unwrap();
        let mut fields: Vec<String> = body.as_object().unwrap().keys().cloned().collect();
        fields.sort();
        fields
    };
    // What a 0.52 desk's invitations carry: no kind. Its `Claim` refuses a
    // field it does not know, so the claim is the 0.52 claim exactly.
    assert_eq!(fields(None, DeviceRole::Owner), ["name", "secret"]);
    assert_eq!(fields(None, DeviceRole::Companion), ["name", "secret"]);
    assert_eq!(
        fields(None, DeviceRole::Relay),
        ["name", "purpose", "secret"]
    );
    // Only a desktop invitation is claimed with its kind.
    assert_eq!(
        fields(Some(PairKind::Desktop), DeviceRole::Owner),
        ["kind", "name", "secret"]
    );
    // A 0.52 payload, with no kind field at all, reads as kind-less.
    let old = serde_json::to_value(payload(None, DeviceRole::Owner)).unwrap();
    assert!(old.get("kind").is_none(), "{old}");
}

#[tokio::test]
async fn unconfirmed_grant_opens_no_door() {
    let h = Harness::new().await;
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    let (private, _) = sealed::keypair().unwrap();
    claim(&pairing, &private, json!({"kind": "desktop"})).await;
    // Nothing opens until yes: the key is told it waits, and is listed nowhere.
    assert_eq!(door(&h, &private).await, sealed::UNCONFIRMED);
    assert!(h.remote.devices().is_empty());
    let saved: Value =
        serde_json::from_slice(&fs::read(h.root.path().join("remote.json")).unwrap()).unwrap();
    assert_eq!(saved["grants"], json!([]), "a 0.52 reader sees no grant");
    h.remote.confirm(&pairing.id, true, None).unwrap();
    assert_eq!(door(&h, &private).await, Vec::<u8>::new(), "seated");
    assert_eq!(h.remote.devices().len(), 1);
}

#[tokio::test]
async fn both_desks_show_the_same_code() {
    let h = Harness::new().await;
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    assert_eq!(h.remote.pairing_claim(&pairing.id).unwrap(), None);
    let (private, _) = sealed::keypair().unwrap();
    let (_, code) = claim(&pairing, &private, json!({"kind": "desktop"})).await;
    let shown = h.remote.pairing_claim(&pairing.id).unwrap().unwrap();
    assert_eq!(shown.code.as_deref(), Some(code.as_str()));
    assert_eq!(code.len(), 6);
    assert_eq!(shown.name, "Studio");
    assert_eq!(shown.kind, PairKind::Desktop);
    // As the wire's poll answers it.
    let polled = h
        .remote
        .pairing(None, None, Some(pairing.id.clone()), false)
        .unwrap();
    assert_eq!(polled["code"], code.as_str());
    // A second claim of the same invitation is another handshake: another
    // code, and refused, since the first holds the window.
    let (other, _) = sealed::keypair().unwrap();
    let body = json!({"secret": pairing.payload.secret, "name": "Other", "kind": "desktop"});
    assert!(
        client::claim_as(&pairing.payload, &other, &body)
            .await
            .is_err()
    );
    assert_eq!(
        h.remote.pairing_claim(&pairing.id).unwrap().unwrap().code,
        Some(code)
    );
}

#[tokio::test]
async fn confirm_is_desk_only() {
    let h = Harness::new().await;
    // An owner phone sees nothing to confirm with, and is refused.
    let phone = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Phone))
        .unwrap();
    let (owner_phone, _) = sealed::keypair().unwrap();
    claim(&phone, &owner_phone, json!({})).await;
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    let (desktop, _) = sealed::keypair().unwrap();
    claim(&pairing, &desktop, json!({"kind": "desktop"})).await;
    let mut socket = h.socket(&owner_phone).await.unwrap();
    read(&mut socket).await;
    send(
        &mut socket,
        json!({"id": 1, "cmd": "remote.confirm", "params": {"id": pairing.id, "yes": true}}),
    )
    .await;
    let refused = read(&mut socket).await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"], "Do this at a desk.", "{refused}");
    // Nor can it make a desktop invitation to confirm for itself.
    send(
        &mut socket,
        json!({"id": 2, "cmd": "remote.pairing", "params": {"kind": "desktop", "role": "owner"}}),
    )
    .await;
    assert_eq!(read(&mut socket).await["ok"], false);
    assert_eq!(door(&h, &desktop).await, sealed::UNCONFIRMED);
}

#[tokio::test]
async fn no_deletes_it() {
    let h = Harness::new().await;
    // A desktop paired before, pairing again: no gives its old grant back.
    let before = h.remote.pairing_v2(DeviceRole::Owner).unwrap();
    let (again, _) = sealed::keypair().unwrap();
    claim(&before, &again, json!({})).await;
    let ids = |h: &Harness| {
        h.remote
            .devices()
            .into_iter()
            .map(|device| (device.id, device.kind))
            .collect::<Vec<_>>()
    };
    let kept = ids(&h);
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    claim(&pairing, &again, json!({"kind": "desktop"})).await;
    h.remote.confirm(&pairing.id, false, None).unwrap();
    assert_eq!(ids(&h), kept);
    assert_eq!(door(&h, &again).await, Vec::<u8>::new(), "seated");
    // A new one: no leaves nothing at all.
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    let (new, _) = sealed::keypair().unwrap();
    claim(&pairing, &new, json!({"kind": "desktop"})).await;
    h.remote.confirm(&pairing.id, false, None).unwrap();
    assert_eq!(ids(&h), kept);
    assert_eq!(door(&h, &new).await, sealed::DEVICE_REJECTED);
    // The invitation is done either way.
    assert!(h.remote.confirm(&pairing.id, true, None).is_err());
    assert!(!h.remote.pairing_open());
}

#[tokio::test]
async fn unanswered_is_deleted_after_five_minutes() {
    let h = Harness::new().await;
    let pairing = h
        .remote
        .pairing_as(DeviceRole::Owner, Some(PairKind::Desktop))
        .unwrap();
    let (private, _) = sealed::keypair().unwrap();
    claim(&pairing, &private, json!({"kind": "desktop"})).await;
    // Just short of five minutes it waits.
    h.remote.sweep_unconfirmed(now() + 5 * 60_000 - 10_000);
    assert!(h.remote.pairing_claim(&pairing.id).unwrap().is_some());
    assert_eq!(door(&h, &private).await, sealed::UNCONFIRMED);
    // Past them it is gone, as a no.
    h.remote.sweep_unconfirmed(now() + 5 * 60_000 + 1);
    assert!(h.remote.pairing_claim(&pairing.id).is_err());
    assert!(h.remote.confirm(&pairing.id, true, None).is_err());
    assert_eq!(door(&h, &private).await, sealed::DEVICE_REJECTED);
    assert!(h.remote.devices().is_empty());
    let saved: Value =
        serde_json::from_slice(&fs::read(h.root.path().join("remote.json")).unwrap()).unwrap();
    assert!(saved.get("unconfirmed").is_none(), "{saved}");
}
