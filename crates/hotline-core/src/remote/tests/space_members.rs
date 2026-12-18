//! What a Space's member list grants at a desk's device door, and what
//! ends with it: real desks, real handshakes, real signatures. A desk joins
//! here the way a pairing admits it (the joiner's own subject, the
//! admission, the hand-over); how a pairing gets there over a link is
//! `tests/link/members.rs`.
use super::space_phone::add_owner;
use super::*;
use crate::contract::{Space, SpaceMemberKind, SpaceMemberRecord};
use crate::linked::{self, Record, SpaceBinding};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

fn key(h: &Harness) -> String {
    URL_SAFE_NO_PAD.encode(h.remote.noise_keys().unwrap().1)
}
fn private(h: &Harness) -> [u8; 32] {
    h.remote.noise_keys().unwrap().0
}
fn id(h: &Harness) -> String {
    h.remote.status_desktop_id()
}
fn list(h: &Harness) -> crate::members::Members {
    crate::members::members(&h.desk.log, &crate::remote::members::verify)
        .unwrap()
        .unwrap()
}
/// Every record the desk holds, as it stores and sends them.
fn records(h: &Harness) -> Vec<SpaceMemberRecord> {
    list(h).records()
}
fn founded(h: &Harness) -> Space {
    let space = crate::spaces::ensure(&h.desk.log).unwrap();
    h.remote.found_members().unwrap();
    space
}
/// `joiner` is added by `admitter`, as a pairing between them ends.
fn admit(admitter: &Harness, joiner: &Harness) {
    let space = crate::spaces::stored(&admitter.desk.log).unwrap().unwrap();
    crate::spaces::join(&joiner.desk.log, &space).unwrap();
    let subject = joiner.remote.member_subject().unwrap();
    admitter.remote.admit_member(subject).unwrap();
    joiner
        .remote
        .join_members(list(admitter).root(), records(admitter))
        .unwrap();
}
/// `desk` hears `from`'s list, as it does over a link between members, and
/// the sweep that follows any change runs.
fn hears(desk: &Harness, from: &Harness) -> crate::members::Change {
    let change = desk.remote.merge_members(records(from)).unwrap();
    desk.remote.members_changed(&change);
    desk.remote.sweep_space_grants();
    change
}
/// A served desk: a server, by its kind in the list.
async fn served() -> Harness {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let desk = Arc::new(Desk::open_with_store(root.path(), store.clone()).unwrap());
    let listener = loopback();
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
    tokio::time::timeout(ANSWER, async {
        while !remote.status().enabled {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let identity: Identity =
        serde_json::from_slice(&remote.identity.read().unwrap().unwrap()).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(rustls::pki_types::CertificateDer::from(
            identity.certificate.clone(),
        ))
        .unwrap();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let http = reqwest::Client::builder()
        .no_proxy()
        .add_root_certificate(reqwest::Certificate::from_der(&identity.certificate).unwrap())
        .build()
        .unwrap();
    Harness {
        root,
        remote,
        desk,
        store,
        http,
        tls: TlsConnector::from(Arc::new(config)),
    }
}
/// The desk as another computer dials it, pinned to its key.
fn at(h: &Harness) -> client::PairedDesk {
    client::PairedDesk {
        desk_id: id(h),
        name: "Desk".into(),
        url: h.endpoint(),
        desk_key: key(h),
        relay: None,
        public: None,
        relay_declined: false,
    }
}
/// The seat `private` is given at the desk's device door, by its hello.
async fn seated(h: &Harness, private: &[u8; 32]) -> Option<(PhoneSocket, Value)> {
    let mut socket = h.socket(private).await?;
    let hello = read(&mut socket).await;
    assert_eq!(hello["type"], "hello");
    Some((socket, hello))
}
fn can(hello: &Value, capability: &str) -> bool {
    hello["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c == capability)
}
async fn ask(socket: &mut PhoneSocket, id: u32, cmd: &str, params: Value) -> Value {
    send(socket, json!({"id": id, "cmd": cmd, "params": params})).await;
    loop {
        let reply = read(socket).await;
        if reply["id"] == id {
            return reply;
        }
    }
}
/// A link between two desks as each keeps it once it is confirmed in
/// `space`, written on `a`'s side.
fn link(a: &Harness, b: &Harness, space: &Space, dials: bool) {
    let record = Record {
        desk_id: id(b),
        name: "Linked".into(),
        dials,
        key: Some(key(b)),
        endpoints: None,
        teammates: Vec::new(),
        paused: false,
        called: None,
        whole: false,
        asked_at: None,
        declined_at: None,
        asking: false,
        space: Some(SpaceBinding::Bound {
            id: space.id.clone(),
            key: key(b),
        }),
        unconfirmed: None,
        ask_open: false,
        admission: None,
        found: false,
        found_claim: None,
    };
    linked::save(&a.desk.log, &record).unwrap();
}
/// Two desks of one Space the way 0.53.0-beta.3 left them: `a`'s window
/// operates `b`, and their teammates are linked.
async fn beta3_pair(a: &Harness, b: &Harness, space: &Space) {
    crate::spaces::join(&b.desk.log, space).unwrap();
    add_owner(a, b).await;
    link(a, b, space, true);
    link(b, a, space, false);
}
fn convertible(answer: &Value) -> Vec<(String, String)> {
    answer["desks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|desk| {
            (
                desk["deskId"].as_str().unwrap().to_string(),
                desk["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}
async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    tokio::time::timeout(ANSWER, async {
        while !holds() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

#[tokio::test]
async fn a_desktop_members_key_opens_a_member_desktop_and_a_member_server_as_a_desktop_owner_with_no_pairing()
 {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let server = served().await;
    founded(&studio);
    // Before either is in the list, the key is no one's.
    assert!(mini.socket(&private(&studio)).await.is_none());
    admit(&studio, &mini);
    admit(&studio, &server);
    hears(&mini, &studio);
    assert_eq!(
        studio.remote.member(&key(&server)).unwrap().kind,
        SpaceMemberKind::Server
    );
    for desk in [&mini, &server] {
        assert!(desk.remote.devices().is_empty(), "nothing was paired");
        let (_, hello) = seated(desk, &private(&studio)).await.unwrap();
        // The desk-only set and no phone's sync: a desktop owner's seat.
        assert!(can(&hello, "spacePhoneAdmission") && can(&hello, "deskInvitations"));
        assert!(!can(&hello, "spacePhoneSync"));
        assert!(can(&hello, "spaceMembers"));
    }
    // The window's client opens it as a member row, under the desk's own
    // key; no other client in the core holds that key, so none of them can.
    let window = studio.remote.window_client().member_row();
    for desk in [&mini, &server] {
        assert!(window.open(&at(desk), None).await.is_ok());
        let error = client::Client::new(studio.store.clone())
            .open(&at(desk), None)
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("Pair this device"), "{error}");
    }
    // The other desktop's window opens the server the same way, and a key
    // that is in no list opens nothing.
    assert!(
        mini.remote
            .window_client()
            .member_row()
            .open(&at(&server), None)
            .await
            .is_ok()
    );
    let (stranger, _) = sealed::keypair().unwrap();
    assert!(mini.socket(&stranger).await.is_none());
}

#[tokio::test]
async fn a_server_members_key_is_refused_an_owner_seat_and_a_server_opens_no_member_desk() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let server = served().await;
    founded(&studio);
    admit(&studio, &mini);
    admit(&studio, &server);
    hears(&mini, &studio);
    for desk in [&studio, &mini] {
        assert_eq!(
            client::door_as(&at(desk), &private(&server)).await.unwrap(),
            sealed::DEVICE_REJECTED
        );
    }
    // Its own window client, were it to have a window, is handed no key.
    assert!(
        server
            .remote
            .window_client()
            .member_row()
            .open(&at(&mini), None)
            .await
            .is_err()
    );
    assert!(server.remote.member_desks().is_empty());
    // A server signs nobody out and switches nothing for the Space.
    let refused = server
        .remote
        .space_remove(&id(&mini), None, false, false)
        .unwrap_err();
    assert!(refused.contains("server"), "{refused}");
    assert!(server.remote.space_set_comms(false).is_err());
    assert!(server.remote.space_convert(true, None).await.is_err());
    assert!(studio.remote.member(&key(&mini)).is_some());
}

#[tokio::test]
async fn a_space_scan_bundles_only_paired_desks_and_reaches_an_unpaired_member_by_the_list() {
    use crate::contract::SpacePhoneMember;

    let studio = Harness::new().await;
    let paired = Harness::new().await;
    let mini = Harness::new().await;
    let space = founded(&studio);
    add_owner(&studio, &paired).await;
    admit(&studio, &paired);
    admit(&studio, &mini);

    // The member bridge really can issue a URL, but Studio has no pin for it.
    let (mut socket, hello) = seated(&mini, &private(&studio)).await.unwrap();
    assert!(can(&hello, "spacePhone"));
    let reply = ask(
        &mut socket,
        1,
        "spaces.pair_phone",
        json!({"id":space.id,"deskId":id(&mini),"members":[]}),
    )
    .await;
    assert_eq!(reply["ok"], true);
    let unpinned = SpacePhoneMember {
        desk_id: id(&mini),
        url: reply["result"]["url"].as_str().unwrap().to_owned(),
    };
    let pinned = SpacePhoneMember {
        desk_id: id(&paired),
        url: paired
            .remote
            .space_phone(space.id.clone(), &id(&paired), vec![])
            .unwrap()
            .url,
    };
    let scan = |members| {
        studio
            .remote
            .space_phone(space.id.clone(), "local", members)
    };
    assert_eq!(
        scan(vec![pinned.clone(), unpinned]).err().as_deref(),
        Some("Check the desks in this Space and start pairing again.")
    );
    let qr = scan(vec![pinned]).unwrap();
    let (phone, _) = sealed::keypair().unwrap();
    let answer = sealed_network::claim(&studio, &qr, &phone).await.unwrap();
    assert_eq!(answer["spacePhone"]["members"][0]["deskId"], id(&paired));
    hears(&mini, &studio);
    assert!(mini.remote.devices().is_empty());
    assert!(mini.socket(&phone).await.is_some());
}

#[tokio::test]
async fn a_phone_that_joined_once_opens_a_desk_another_desk_added_later_and_reads_the_list_it_enforces()
 {
    let studio = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    // The Space's QR at a desktop: a grant there, and a device of the Space.
    let qr = studio
        .remote
        .space_phone(space.id.clone(), "local", vec![])
        .unwrap();
    let (phone, phone_public) = sealed::keypair().unwrap();
    sealed_network::claim(&studio, &qr, &phone).await.unwrap();
    let phone_key = URL_SAFE_NO_PAD.encode(phone_public);
    assert_eq!(
        studio.remote.member(&phone_key).unwrap().kind,
        SpaceMemberKind::Phone
    );
    // Studio adds the mini; the mini, a different desk, adds the den later.
    let mini = Harness::new().await;
    let den = Harness::new().await;
    admit(&studio, &mini);
    admit(&mini, &den);
    hears(&studio, &mini);
    assert!(
        den.remote.devices().is_empty(),
        "the phone never paired here"
    );
    let (mut socket, hello) = seated(&den, &phone).await.unwrap();
    assert!(can(&hello, "spacePhoneSync"), "a phone owner's seat");
    assert!(!can(&hello, "spacePhoneAdmission") && !can(&hello, "deskInvitations"));
    assert!(can(&hello, "spaceMembers"));
    // Straight after the hello, as the phone asks.
    let reply = ask(&mut socket, 1, "spaces.members", json!({})).await;
    assert_eq!(reply["ok"], true, "{reply}");
    let answer = &reply["result"];
    assert_eq!(answer["space"]["id"], space.id);
    let desks = answer["desks"].as_array().unwrap();
    let own: Vec<&Value> = desks.iter().filter(|desk| desk["self"] == true).collect();
    assert_eq!(own.len(), 1, "exactly one row is the desk that answered");
    assert_eq!(own[0]["deskId"], hello["desktopId"]);
    assert!(desks.len() == 3 && desks.len() <= 64);
    for desk in desks {
        let id = desk["deskId"].as_str().unwrap();
        assert!(
            (1..=64).contains(&id.len())
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        );
        let key = desk["key"].as_str().unwrap();
        assert!(
            key.len() == 43
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        );
        assert_eq!(desk["kind"], "desktop");
    }
    assert_eq!(answer["devices"][0]["kind"], "phone");
    let served = answer["records"].as_array().unwrap();
    assert!(!served.is_empty() && served.len() <= 1024);
    let ids: Vec<&str> = served
        .iter()
        .map(|record| {
            record["ext"]["id"]
                .as_str()
                .expect("every copy names its id")
        })
        .collect();
    for entry in answer["log"].as_array().unwrap() {
        assert!(ids.contains(&entry["id"].as_str().unwrap()));
    }
    // The answering desk says where it is in its own copy; none of that is
    // in a record as it is stored, signed or sent between desks.
    let own_record = served
        .iter()
        .find(|record| record["type"] == "desk" && record["subject"]["key"] == key(&den))
        .unwrap();
    assert_eq!(
        own_record["subject"]["reach"],
        json!(den.remote.status().endpoints)
    );
    for stored in records(&den) {
        assert!(stored.subject.reach.is_none() && !stored.ext.contains_key("id"));
        assert!(ids.contains(&crate::members::record_id(&stored).unwrap().as_str()));
    }
    // The phone reads; it changes nothing about who is in the Space.
    for (cmd, params) in [
        ("spaces.remove", json!({"id": id(&mini)})),
        ("spaces.set_comms", json!({"on": false})),
        ("spaces.convert", json!({})),
        ("spaces.convert_proof", json!({"deskId": id(&mini)})),
        ("spaces.tie", json!({"deskId": id(&mini)})),
        ("spaces.leave", json!({"id": space.id})),
    ] {
        let reply = ask(&mut socket, 2, cmd, params).await;
        assert_eq!(reply["ok"], false, "{cmd}: {reply}");
    }
    assert!(den.remote.member(&key(&mini)).is_some() && list(&den).comms);
}

#[tokio::test]
async fn a_desk_with_no_member_list_says_no_space_members_and_answers_null() {
    let home = Harness::new().await;
    let phone = home.pair_role(DeviceRole::Owner).await;
    let qr = home
        .remote
        .pairing_as(DeviceRole::Owner, Some(crate::contract::PairKind::Phone))
        .unwrap();
    let (kinded, _) = sealed::keypair().unwrap();
    sealed_network::claim(&home, &qr, &kinded).await.unwrap();
    let (mut socket, hello) = seated(&home, &kinded).await.unwrap();
    assert!(!can(&hello, "spaceMembers"));
    let reply = ask(&mut socket, 1, "spaces.members", json!({})).await;
    assert_eq!(
        (&reply["ok"], &reply["result"]),
        (&json!(true), &Value::Null)
    );
    // A grant from before kinds reads no list at all.
    let (mut legacy, _) = seated(&home, &phone.private).await.unwrap();
    assert_eq!(
        ask(&mut legacy, 1, "spaces.members", json!({})).await["ok"],
        false
    );
}

#[tokio::test]
async fn a_companion_at_the_real_door_reads_no_list_and_changes_nothing_about_the_space() {
    // Through the real door: a companion asks for each and is refused, and
    // nobody joined or left.
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let space = founded(&studio);
    admit(&studio, &mini);
    let companion = studio.pair_companion().await;
    let (mut socket, hello) = seated(&studio, &companion.private).await.unwrap();
    assert!(!can(&hello, "spaceMembers"));
    for (cmd, params) in [
        ("spaces.members", json!({})),
        (
            "spaces.remove",
            json!({"id": id(&mini), "compromised": true}),
        ),
        ("spaces.set_comms", json!({"on": false})),
        ("spaces.convert", json!({})),
        ("spaces.tie", json!({"deskId": id(&mini)})),
        (
            "spaces.pair_phone",
            json!({"id": space.id, "deskId": "local", "members": []}),
        ),
        ("remote.pairing", json!({"kind": "desktop"})),
    ] {
        let reply = ask(&mut socket, 3, cmd, params).await;
        assert_eq!(reply["ok"], false, "{cmd}: {reply}");
    }
    assert_eq!(list(&studio).desks.len(), 2);
    assert_eq!(list(&studio).devices, [] as [crate::members::Member; 0]);
}

#[tokio::test]
async fn the_space_comms_switch_is_a_setting_and_answers_no_first_contact_card() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let space = founded(&studio);
    admit(&studio, &mini);
    link(&studio, &mini, &space, false);
    let grants = |h: &Harness| {
        h.desk
            .log
            .of_kinds(&crate::log::StreamId::Room, &["collaboration_informed"])
            .len()
    };
    assert!(list(&studio).comms);
    for on in [false, true] {
        studio.remote.space_set_comms(on).unwrap();
        hears(&mini, &studio);
        assert_eq!((list(&studio).comms, list(&mini).comms), (on, on));
    }
    // On is on for the desks' doors. Nobody's teammate was granted anything
    // by it: a first message from the other desk still waits on its card.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!((grants(&studio), grants(&mini)), (0, 0));
    let log = studio.remote.space_members_served().unwrap().members.log;
    let said: Vec<Option<bool>> = log.iter().filter_map(|entry| entry.on.map(Some)).collect();
    assert_eq!(said.len(), 2, "each change says its value");
    assert!(said.contains(&Some(true)) && said.contains(&Some(false)));
}

#[tokio::test]
async fn convert_lists_only_desks_both_linked_and_operated_and_ties_the_older_pairing_to_the_member()
 {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let den = Harness::new().await;
    let attic = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    // The mini: linked and operated. The den: teammates linked, never
    // operated. The attic: operated, in the Space, never linked.
    beta3_pair(&studio, &mini, &space).await;
    crate::spaces::join(&den.desk.log, &space).unwrap();
    link(&studio, &den, &space, true);
    link(&den, &studio, &space, false);
    crate::spaces::join(&attic.desk.log, &space).unwrap();
    add_owner(&studio, &attic).await;

    // Nothing converted by itself: no list anywhere, and no key seated.
    assert!(studio.remote.members_answer().is_none());
    assert!(mini.socket(&private(&studio)).await.is_none());
    let listed = studio.remote.space_convert(true, None).await.unwrap();
    assert_eq!(convertible(&listed), [(id(&mini), "desktop".to_string())]);
    assert!(
        studio.remote.members_answer().is_none(),
        "a dry run changes nothing"
    );

    assert_eq!(
        confirm_conversion(&studio.remote).await.unwrap(),
        Value::Null
    );
    let both = {
        let mut keys = vec![key(&studio), key(&mini)];
        keys.sort();
        keys
    };
    for desk in [&studio, &mini] {
        let mut keys: Vec<String> = list(desk)
            .desks
            .iter()
            .map(|d| d.subject.key.clone())
            .collect();
        keys.sort();
        assert_eq!(keys, both);
    }
    // The member key is the key the link trusted, and each desk now seats
    // the other's desk key; the den and the attic are in no list.
    assert!(seated(&mini, &private(&studio)).await.is_some());
    assert!(seated(&studio, &private(&mini)).await.is_some());
    for outside in [&den, &attic] {
        assert!(outside.remote.members_answer().is_none());
        assert!(studio.remote.member(&key(outside)).is_none());
        assert!(studio.socket(&private(outside)).await.is_none());
        assert!(outside.socket(&private(&studio)).await.is_none());
    }
    // The older pairing is the member's now, not a door beside it.
    let tied: Vec<Option<String>> = lock(&mini.remote.state)
        .saved
        .grants
        .iter()
        .map(|grant| grant.member.clone())
        .collect();
    assert_eq!(tied, [Some(key(&studio))]);
    assert_eq!(
        convertible(&studio.remote.space_convert(true, None).await.unwrap()),
        []
    );
}

#[tokio::test]
async fn a_conversion_never_adds_a_desk_that_appeared_after_the_preview() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let later = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    beta3_pair(&studio, &mini, &space).await;
    let shown = studio.remote.space_convert(true, None).await.unwrap();
    assert_eq!(convertible(&shown).len(), 1);
    beta3_pair(&studio, &later, &space).await;
    for expected in [None, shown["preview"].as_str()] {
        let refused = studio
            .remote
            .space_convert(false, expected)
            .await
            .unwrap_err();
        assert!(refused.contains("Review the list"));
        for desk in [&studio, &mini, &later] {
            assert!(desk.remote.members_answer().is_none());
        }
    }
    confirm_conversion(&studio.remote).await.unwrap();
    assert_eq!(list(&studio).desks.len(), 3);
}

#[tokio::test]
async fn a_conversion_refuses_a_desk_that_says_another_space_or_holds_another_root() {
    let studio = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    // Linked and operated, but the desk itself says a Space of its own.
    let elsewhere = Harness::new().await;
    crate::spaces::rename(&elsewhere.desk.log, "DFAM").unwrap();
    add_owner(&studio, &elsewhere).await;
    link(&studio, &elsewhere, &space, true);
    link(&elsewhere, &studio, &space, false);
    // Linked and operated in this Space, with a root of its own already.
    let rooted = Harness::new().await;
    beta3_pair(&studio, &rooted, &space).await;
    rooted.remote.found_members().unwrap();
    founded(&studio);

    assert_eq!(
        convertible(&studio.remote.space_convert(true, None).await.unwrap()),
        []
    );
    assert!(confirm_conversion(&studio.remote).await.is_err());
    assert_eq!(list(&studio).desks.len(), 1);
    assert!(studio.remote.member(&key(&rooted)).is_none());
    assert!(rooted.socket(&private(&studio)).await.is_none());
}

#[tokio::test]
async fn a_removed_desks_member_key_and_its_older_window_key_are_refused_and_its_sockets_end() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let den = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    beta3_pair(&studio, &mini, &space).await;
    confirm_conversion(&studio.remote).await.unwrap();
    admit(&studio, &den);
    hears(&mini, &studio);

    // Studio is on the mini three ways: its window's 0.53 pairing, its
    // desk key as a member, and the same member key on the den.
    let window = client::Client::new(studio.store.clone());
    let mut paired = window.open(&at(&mini), None).await.unwrap();
    assert!(paired.next().await.is_some());
    let (mut on_mini, _) = seated(&mini, &private(&studio)).await.unwrap();
    let (mut on_den, _) = seated(&den, &private(&studio)).await.unwrap();

    // What the dialog shows first: nothing else falls, and the den, which
    // studio added, stays.
    let dry = mini
        .remote
        .space_remove(&id(&studio), None, false, true)
        .unwrap();
    assert_eq!(dry["falls"], json!([]));
    assert!(
        dry["keeps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|kept| kept["id"] == id(&den) && kept["kind"] == "desktop")
    );
    assert!(mini.remote.member(&key(&studio)).is_some());

    mini.remote
        .space_remove(&id(&studio), None, false, false)
        .unwrap();
    sealed_network::closed(&mut on_mini.socket).await;
    let ended = tokio::time::timeout(ANSWER, paired.next()).await.unwrap();
    assert!(!matches!(ended, Some(Ok(Message::Text(_)))), "{ended:?}");
    assert!(mini.socket(&private(&studio)).await.is_none());
    assert!(matches!(
        window.open(&at(&mini), None).await,
        Err(client::OpenError::Revoked)
    ));
    assert!(mini.remote.devices().is_empty(), "the older grant is gone");
    until("the mini's link with studio ends too", || {
        linked::record(&mini.desk.log, &id(&studio)).is_none()
    })
    .await;

    // The den hears of it from the mini and ends studio's session there.
    assert!(hears(&den, &mini).removed.contains(&key(&studio)));
    sealed_network::closed(&mut on_den.socket).await;
    assert!(den.socket(&private(&studio)).await.is_none());
    assert!(
        den.remote.member(&key(&mini)).is_some(),
        "what it added stays"
    );

    // An old copy of the list, from before the removal, brings nobody back.
    let stale = list(&studio).records();
    den.remote.merge_members(stale).unwrap();
    assert!(den.socket(&private(&studio)).await.is_none());
    // Studio, hearing its own removal, keeps nothing the Space gave it.
    assert!(hears(&studio, &mini).removed_self);
    assert!(studio.socket(&private(&mini)).await.is_none());
    until("studio left the Space", || {
        crate::spaces::current(&studio.desk.log).is_none()
    })
    .await;
}

#[tokio::test]
async fn a_removed_phones_key_is_refused_on_every_desk_and_its_own_grant_goes_with_it() {
    let studio = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    let qr = studio
        .remote
        .space_phone(space.id.clone(), "local", vec![])
        .unwrap();
    let (phone, phone_public) = sealed::keypair().unwrap();
    sealed_network::claim(&studio, &qr, &phone).await.unwrap();
    let phone_key = URL_SAFE_NO_PAD.encode(phone_public);
    let mini = Harness::new().await;
    admit(&studio, &mini);
    let (mut at_studio, _) = seated(&studio, &phone).await.unwrap();
    let (mut at_mini, _) = seated(&mini, &phone).await.unwrap();
    assert_eq!(
        ask(
            &mut at_mini,
            1,
            "mobile.push_register",
            json!({"token": "ExponentPushToken[abc]", "platform": "ios"})
        )
        .await["ok"],
        true
    );
    assert_eq!(
        crate::remote::push_targets(mini.root.path()).tokens,
        ["ExponentPushToken[abc]"]
    );

    let device = studio.remote.devices()[0].id.clone();
    studio
        .remote
        .space_remove(&device, None, false, false)
        .unwrap();
    sealed_network::closed(&mut at_studio.socket).await;
    assert!(studio.socket(&phone).await.is_none());
    assert!(studio.remote.devices().is_empty());
    assert!(
        lock(&studio.remote.state)
            .saved
            .space_phone_revoked
            .contains(&phone_key)
    );
    // No older admission pairs it back by itself.
    assert!(
        studio
            .remote
            .space_admission(&space.id, &id(&studio), &phone_key)
            .is_err()
    );

    assert_eq!(
        hears(&mini, &studio).removed,
        std::slice::from_ref(&phone_key)
    );
    sealed_network::closed(&mut at_mini.socket).await;
    assert!(mini.socket(&phone).await.is_none());
    assert_eq!(
        crate::remote::push_targets(mini.root.path()).tokens,
        [] as [String; 0]
    );
    assert!(mini.remote.member(&phone_key).is_none());
}

#[tokio::test]
async fn removing_a_compromised_desk_takes_everything_it_added_out_of_the_space_everywhere() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let den = Harness::new().await;
    let kept = Harness::new().await;
    founded(&studio);
    admit(&studio, &mini);
    admit(&studio, &kept);
    // The mini adds a desk and a phone of its own.
    admit(&mini, &den);
    let (phone, phone_public) = sealed::keypair().unwrap();
    let phone_key = URL_SAFE_NO_PAD.encode(phone_public);
    mini.remote
        .admit_member(crate::contract::SpaceMemberSubject {
            id: "phone".into(),
            key: phone_key.clone(),
            sign_key: None,
            name: Some("Phone".into()),
            reach: None,
            kind: Some(SpaceMemberKind::Phone),
        })
        .unwrap();
    for desk in [&studio, &kept, &den] {
        hears(desk, &mini);
    }
    let (mut den_on_kept, _) = seated(&kept, &private(&den)).await.unwrap();
    let (mut phone_on_kept, _) = seated(&kept, &phone).await.unwrap();
    assert!(seated(&studio, &phone).await.is_some());

    let names = |rows: &Value| {
        let mut ids: Vec<String> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    };
    let mut added = vec![id(&den), "phone".to_string()];
    added.sort();
    let plain = studio
        .remote
        .space_remove(&id(&mini), None, false, true)
        .unwrap();
    assert_eq!(
        (names(&plain["falls"]), names(&plain["keeps"])),
        (vec![], added.clone())
    );
    let lost = studio
        .remote
        .space_remove(&id(&mini), None, true, true)
        .unwrap();
    assert_eq!(
        (names(&lost["falls"]), names(&lost["keeps"])),
        (added, vec![])
    );

    studio
        .remote
        .space_remove(&id(&mini), None, true, false)
        .unwrap();
    for gone in [&mini, &den] {
        assert!(studio.remote.member(&key(gone)).is_none());
        assert!(studio.socket(&private(gone)).await.is_none());
    }
    assert!(studio.socket(&phone).await.is_none());
    assert!(studio.remote.member(&key(&kept)).is_some());

    // The desk that stays hears it once and cuts all three off.
    let change = hears(&kept, &studio);
    assert_eq!(change.removed.len(), 3);
    sealed_network::closed(&mut den_on_kept.socket).await;
    sealed_network::closed(&mut phone_on_kept.socket).await;
    for gone in [&mini, &den] {
        assert!(kept.socket(&private(gone)).await.is_none());
    }
    assert!(kept.socket(&phone).await.is_none());
    assert!(seated(&kept, &private(&studio)).await.is_some());
    // The den, told, leaves on the spot and trusts nobody by the old list.
    assert!(hears(&den, &studio).removed_self);
    assert!(den.socket(&private(&studio)).await.is_none());
    until("the den left the Space", || {
        crate::spaces::current(&den.desk.log).is_none()
    })
    .await;
    // The compromised desk signing the den back in changes nothing here.
    let forged = mini
        .remote
        .admit_member(den.remote.member_subject().unwrap());
    if forged.is_ok() {
        kept.remote.merge_members(records(&mini)).unwrap();
    }
    assert!(kept.remote.member(&key(&den)).is_none());
}

#[tokio::test]
async fn leaving_with_links_wipes_what_the_space_gave_and_none_of_it_is_usable_in_the_next_space() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    beta3_pair(&studio, &mini, &space).await;
    confirm_conversion(&studio.remote).await.unwrap();
    let qr = mini
        .remote
        .pairing_as(DeviceRole::Owner, Some(crate::contract::PairKind::Phone))
        .unwrap();
    let (own_phone, _) = sealed::keypair().unwrap();
    sealed_network::claim(&mini, &qr, &own_phone).await.unwrap();
    let (mut member, _) = seated(&mini, &private(&studio)).await.unwrap();
    let window = client::Client::new(studio.store.clone());
    assert!(window.open(&at(&mini), None).await.is_ok());
    assert!(linked::record(&mini.desk.log, &id(&studio)).is_some());
    let old = records(&mini);

    // Nobody else has to agree, and the link does not have to go first.
    mini.remote.space_leave(&space.id).await.unwrap();
    assert!(crate::spaces::current(&mini.desk.log).is_none());
    assert_eq!(linked::records(&mini.desk.log), [] as [Record; 0]);
    assert!(mini.remote.members_answer().is_none());
    sealed_network::closed(&mut member.socket).await;
    assert!(mini.socket(&private(&studio)).await.is_none());
    assert!(
        window.open(&at(&mini), None).await.is_err(),
        "the pairing the Space tied to studio went with it"
    );
    // What the person paired with this desk alone stays.
    assert!(seated(&mini, &own_phone).await.is_some());
    assert_eq!(mini.remote.devices().len(), 1);
    // It signed its own way out: studio, handed the record, drops it.
    let left: Vec<SpaceMemberRecord> = {
        let events = mini.desk.log.load(&crate::log::StreamId::Room);
        events
            .iter()
            .filter(|event| event["kind"] == crate::members::KIND)
            .filter_map(|event| serde_json::from_value(event["record"].clone()).ok())
            .collect()
    };
    assert!(left.is_empty(), "no record of the old Space is kept live");
    assert!(mini.remote.space_leave(&space.id).await.is_err());

    // In another Space, nothing of the old one is read, served or trusted.
    let work = Harness::new().await;
    let other = founded(&work);
    assert_ne!(other.id, space.id);
    admit(&work, &mini);
    let change = mini.remote.merge_members(old.clone()).unwrap();
    assert_eq!(change.dropped, old.len());
    assert!(mini.remote.member(&key(&studio)).is_none());
    assert!(mini.socket(&private(&studio)).await.is_none());
    let served = mini.remote.space_members_served().unwrap();
    assert!(served.records.iter().all(|record| record.space == other.id));
    assert_eq!(served.members.desks.len(), 2);
    // A Space with no list still leaves the old way: its links go first.
    let plain = Harness::new().await;
    let lone = crate::spaces::rename(&plain.desk.log, "Solo").unwrap();
    link(&plain, &work, &lone, false);
    assert!(plain.remote.space_leave(&lone.id).await.is_err());
}

#[tokio::test]
async fn a_desk_told_of_its_own_removal_leaves_at_once_and_keeps_its_teammates_own_pairings() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    founded(&studio);
    admit(&studio, &mini);
    hears(&studio, &mini);
    let own = mini.pair().await;
    let (mut seat, _) = seated(&mini, &private(&studio)).await.unwrap();
    studio
        .remote
        .space_remove(&id(&mini), None, false, false)
        .unwrap();
    assert!(hears(&mini, &studio).removed_self);
    sealed_network::closed(&mut seat.socket).await;
    // The remover's key included: a hostile removal fails closed.
    assert!(mini.socket(&private(&studio)).await.is_none());
    until("the mini left the Space", || {
        crate::spaces::current(&mini.desk.log).is_none()
    })
    .await;
    assert!(mini.socket(&own.private).await.is_some());
    // Coming back is a new admission that names the removal.
    crate::spaces::join(
        &mini.desk.log,
        &crate::spaces::stored(&studio.desk.log).unwrap().unwrap(),
    )
    .unwrap();
    assert!(
        mini.remote
            .join_members(list(&studio).root(), records(&studio))
            .is_err()
    );
    admit(&studio, &mini);
    assert!(seated(&mini, &private(&studio)).await.is_some());
}

/// Security review of the diff, B1: Revoke at a desk holds for a key the
/// Space's list still names, until that key is admitted afresh.
#[tokio::test]
async fn a_member_phone_revoked_at_a_desk_is_refused_there_until_it_is_added_to_the_space_again() {
    let studio = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    let scan = |h: &Harness| {
        h.remote
            .space_phone(space.id.clone(), "local", vec![])
            .unwrap()
    };
    let (phone, phone_public) = sealed::keypair().unwrap();
    sealed_network::claim(&studio, &scan(&studio), &phone)
        .await
        .unwrap();
    let phone_key = URL_SAFE_NO_PAD.encode(phone_public);
    let mini = Harness::new().await;
    admit(&studio, &mini);
    let (mut at_studio, _) = seated(&studio, &phone).await.unwrap();

    // Revoke under Remote on studio: the list still names the phone, and
    // studio's own no stands all the same.
    let device = studio.remote.devices()[0].id.clone();
    studio.remote.revoke(&device).unwrap();
    sealed_network::closed(&mut at_studio.socket).await;
    assert!(studio.remote.member(&phone_key).is_some());
    assert!(studio.socket(&phone).await.is_none(), "revoked, and seated");

    // Removed from the Space and added again by a new scan: every desk
    // seats it once more, the one that held it removed included.
    studio
        .remote
        .space_remove(&device, None, false, false)
        .unwrap();
    assert!(hears(&mini, &studio).removed.contains(&phone_key));
    assert!(mini.socket(&phone).await.is_none());
    sealed_network::claim(&studio, &scan(&studio), &phone)
        .await
        .unwrap();
    assert!(seated(&studio, &phone).await.is_some());
    assert_eq!(hears(&mini, &studio).devices.len(), 1);
    assert!(seated(&mini, &phone).await.is_some());
    for desk in [&studio, &mini] {
        assert!(
            !lock(&desk.remote.state)
                .saved
                .space_phone_revoked
                .contains(&phone_key)
        );
    }
}

/// Security review of the diff, B2: a desk whose linked desk has founded
/// the Space's list founds no second root for the same Space id. It is
/// told which desk to be added from, and that desk's conversion takes it.
#[tokio::test]
async fn a_desk_whose_linked_desk_founded_the_list_founds_no_second_root_and_is_added_from_it() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    // Each operates the other, and their teammates are linked.
    beta3_pair(&studio, &mini, &space).await;
    add_owner(&mini, &studio).await;
    // Studio brought the Space together while the mini could not answer.
    studio.remote.found_members().unwrap();

    let listed = mini.remote.space_convert(true, None).await.unwrap();
    assert_eq!(convertible(&listed), []);
    assert_eq!(listed["addFrom"], "Linked");
    let refused = confirm_conversion(&mini.remote).await.unwrap_err();
    assert_eq!(refused, "Add this desk from Linked.");
    assert!(
        crate::members::members(&mini.desk.log, &crate::remote::members::verify)
            .unwrap()
            .is_none(),
        "the mini pinned no root of its own"
    );

    // Studio's conversion lists it and takes it into the one list.
    let listed = studio.remote.space_convert(true, None).await.unwrap();
    assert_eq!(convertible(&listed), [(id(&mini), "desktop".to_string())]);
    assert!(listed.get("addFrom").is_none());
    confirm_conversion(&studio.remote).await.unwrap();
    assert_eq!(list(&mini).root(), list(&studio).root());
    assert!(mini.remote.member(&key(&studio)).is_some());
    // Both are members now: neither desk offers the conversion again.
    for desk in [&studio, &mini] {
        let again = desk.remote.space_convert(true, None).await.unwrap();
        assert_eq!(convertible(&again), []);
        assert!(again.get("addFrom").is_none());
        assert_eq!(confirm_conversion(&desk.remote).await.unwrap(), Value::Null);
    }
    // Each tied the other's window pairing to the member.
    for (desk, other) in [(&studio, &mini), (&mini, &studio)] {
        let tied: Vec<Option<String>> = lock(&desk.remote.state)
            .saved
            .grants
            .iter()
            .map(|grant| grant.member.clone())
            .collect();
        assert_eq!(tied, [Some(key(other))]);
    }
}

/// The exit for the race B2 leaves: a desk that did found a second root,
/// alone, leaves and is then added from the desk that founded the first.
#[tokio::test]
async fn a_desk_that_founded_a_second_root_alone_leaves_and_joins_the_first() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let space = founded(&studio);
    crate::spaces::join(&mini.desk.log, &space).unwrap();
    mini.remote.found_members().unwrap();
    assert_ne!(list(&mini).root(), list(&studio).root());
    mini.remote.space_leave(&space.id).await.unwrap();
    admit(&studio, &mini);
    assert_eq!(list(&mini).root(), list(&studio).root());
    assert!(seated(&mini, &private(&studio)).await.is_some());
}

/// The condition on handing a removal back at the door: a stolen desk the
/// Space removed signs an honest desk out on a desk that has not heard.
/// The honest desk dials that desk, is refused and handed the record, and
/// does not leave: its own list holds the signer removed.
#[tokio::test]
async fn a_removal_of_this_desk_signed_by_a_desk_it_holds_removed_is_not_taken_at_the_door() {
    let studio = Harness::new().await;
    let stolen = Harness::new().await;
    let stale = Harness::new().await;
    founded(&studio);
    admit(&studio, &stolen);
    admit(&studio, &stale);
    hears(&stolen, &studio);
    // Studio removes the stolen desk; the stale desk does not hear of it.
    studio
        .remote
        .space_remove(&id(&stolen), None, true, false)
        .unwrap();
    // The stolen desk signs studio out and reaches the stale desk first.
    let (forged, _) = stolen.remote.remove_member(&key(&studio), false).unwrap();
    assert!(hears(&stale, &stolen).removed.contains(&key(&studio)));
    // What the stale desk now hands studio at its door.
    let told: Value = serde_json::from_slice(&stale.remote.refusal(&key(&studio))).unwrap();
    let handed: Vec<SpaceMemberRecord> = serde_json::from_value(told["removed"].clone()).unwrap();
    assert_eq!(handed, [forged]);
    assert!(!studio.remote.told_removed(&key(&stale), handed));
    assert!(studio.remote.member(&key(&stale)).is_some());
    assert!(crate::spaces::current(&studio.desk.log).is_some());
    // One signed by a desk studio still holds as a member is taken.
    let (honest, _) = stale.remote.remove_member(&key(&studio), false).unwrap();
    assert!(studio.remote.told_removed(&key(&stale), vec![honest]));
    until("studio left the Space", || {
        crate::spaces::current(&studio.desk.log).is_none()
    })
    .await;
}

#[tokio::test]
async fn a_desk_id_is_written_down_before_the_desk_signs_a_record_that_names_it() {
    // Founding, and converting, on a desk whose id was never saved.
    let alone = Harness::new().await;
    let saved = |h: &Harness| -> Option<Value> {
        serde_json::from_slice(&fs::read(h.root.path().join("remote.json")).ok()?).ok()
    };
    let _ = fs::remove_file(alone.root.path().join("remote.json"));
    founded(&alone);
    assert_eq!(saved(&alone).unwrap()["desktopId"], id(&alone));

    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    beta3_pair(&studio, &mini, &space).await;
    let _ = fs::remove_file(studio.root.path().join("remote.json"));
    confirm_conversion(&studio.remote).await.unwrap();
    assert_eq!(saved(&studio).unwrap()["desktopId"], id(&studio));
    assert_eq!(list(&mini).records()[0].signer, id(&studio));
}

#[test]
fn a_served_list_is_never_more_than_a_phone_takes_and_keeps_removals_then_members() {
    use crate::contract::{SpaceMemberSubject, SpaceMemberType};
    let record = |record_type| SpaceMemberRecord {
        v: 1,
        space: "space".into(),
        record_type,
        subject: SpaceMemberSubject {
            id: "x".into(),
            key: String::new(),
            sign_key: None,
            name: None,
            reach: None,
            kind: None,
        },
        signer: "studio".into(),
        seq: 0,
        ts: 0,
        ext: serde_json::Map::new(),
        sig: String::new(),
    };
    // 600 removals, 16 admissions that stand, 800 others: 1,416 held.
    let mut held = Vec::new();
    for index in 0..800 {
        held.push((format!("c{index:04}"), record(SpaceMemberType::Setting)));
    }
    for index in 0..16 {
        held.push((format!("z{index:04}"), record(SpaceMemberType::Desk)));
    }
    for index in 0..600 {
        held.push((format!("m{index:04}"), record(SpaceMemberType::Remove)));
    }
    let standing_ids: Vec<String> = (0..16).map(|index| format!("z{index:04}")).collect();
    let standing: std::collections::HashSet<&str> =
        standing_ids.iter().map(String::as_str).collect();
    let (served, retired) = crate::remote::space_members::served(held.clone(), &standing);
    assert_eq!(retired, [] as [crate::contract::SpaceRetired; 0]);
    let ids: Vec<&str> = served
        .iter()
        .map(|record| record.ext["id"].as_str().unwrap())
        .collect();
    assert_eq!(served.len(), 1024);
    assert!(
        ids[..600].iter().all(|id| id.starts_with('m')),
        "removals first"
    );
    assert!(ids[600..616].iter().all(|id| id.starts_with('z')));
    assert_eq!(ids[616], "c0000");
    assert_eq!(ids[1023], "c0407");
    // The same cut whatever order the records were held in.
    held.reverse();
    assert_eq!(
        crate::remote::space_members::served(held, &standing).0,
        served
    );
}

#[tokio::test]
async fn revoking_a_tied_window_closes_both_live_owner_connections() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let space = crate::spaces::rename(&studio.desk.log, "DFAM").unwrap();
    beta3_pair(&studio, &mini, &space).await;
    confirm_conversion(&studio.remote).await.unwrap();
    let window = client::Client::new(studio.store.clone());
    let mut paired = window.open(&at(&mini), None).await.unwrap();
    assert!(paired.next().await.is_some());
    let (mut member, _) = seated(&mini, &private(&studio)).await.unwrap();
    let grant = mini.remote.devices()[0].id.clone();
    mini.remote.revoke(&grant).unwrap();
    sealed_network::closed(&mut member.socket).await;
    let ended = tokio::time::timeout(ANSWER, paired.next()).await.unwrap();
    assert!(!matches!(ended, Some(Ok(Message::Text(_)))));
    assert!(mini.socket(&private(&studio)).await.is_none());
    assert!(matches!(
        window.open(&at(&mini), None).await,
        Err(client::OpenError::Revoked)
    ));
}

#[tokio::test]
async fn a_shared_id_removes_only_the_selected_key_and_refuses_a_mismatch() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let other = Harness::new().await;
    founded(&studio);
    admit(&studio, &mini);
    let mut duplicate = other.remote.member_subject().unwrap();
    duplicate.id = id(&mini);
    studio.remote.admit_member(duplicate).unwrap();
    let a = key(&mini);
    let b = key(&other);
    for dry in [true, false] {
        assert!(
            studio
                .remote
                .space_remove(&id(&mini), None, false, dry)
                .is_err()
        );
        assert!(
            studio
                .remote
                .space_remove(&id(&other), Some(&b), false, dry)
                .is_err()
        );
        studio
            .remote
            .space_remove(&id(&mini), Some(&b), false, dry)
            .unwrap();
        assert!(studio.remote.member(&a).is_some());
        assert_eq!(studio.remote.member(&b).is_some(), dry);
    }
    assert!(
        studio
            .remote
            .space_remove(&id(&mini), Some(&b), false, false)
            .is_err()
    );
    assert!(studio.remote.member(&a).is_some());
}

#[tokio::test]
async fn two_removals_at_capacity_both_cut_off_live_access_and_reach_the_phone() {
    use crate::contract::{SpaceMemberSubject, SpaceMemberType};
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let den = Harness::new().await;
    founded(&studio);
    admit(&studio, &mini);
    admit(&studio, &den);
    // Both are seated before the list fills. At capacity a seat reads every
    // one of the 1024 signed records three times (a second in a debug build
    // here), and on a loaded runner that outlasts the five seconds a
    // connection has to authenticate: the desk answers the handshake, then
    // drops it. What this test is about, the removals, happen at capacity.
    let mut live = Vec::new();
    for peer in [&mini, &den] {
        live.push(seated(&studio, &private(peer)).await.unwrap().0);
    }
    let mut junk = Vec::new();
    for i in 0..crate::members::REMOVALS_MAX {
        let subject = SpaceMemberSubject {
            id: format!("unused-{i}"),
            key: URL_SAFE_NO_PAD.encode(Sha256::digest(i.to_be_bytes())),
            sign_key: None,
            name: None,
            reach: None,
            kind: None,
        };
        let mut ext = serde_json::Map::new();
        ext.insert("keeps".into(), json!([]));
        junk.push(
            studio
                .remote
                .sign_member(SpaceMemberType::Remove, subject, ext)
                .unwrap(),
        );
    }
    let filled = studio.remote.merge_members(junk).unwrap();
    assert!(filled.stored && !filled.full && filled.dropped == 0);
    for (peer, live) in [&mini, &den].into_iter().zip(&mut live) {
        studio
            .remote
            .space_remove(&id(peer), Some(&key(peer)), false, false)
            .unwrap();
        sealed_network::closed(&mut live.socket).await;
    }
    let answer = studio.remote.space_members_served().unwrap();
    assert_eq!(answer.records.len(), 1024);
    for peer in [&mini, &den] {
        for kind in [SpaceMemberType::Remove, SpaceMemberType::Desk] {
            assert!(answer.records.iter().any(|r| r.record_type == kind
                && r.subject.key == key(peer)
                && r.subject.id == id(peer)));
        }
    }
}

#[test]
fn a_retired_identity_survives_even_when_its_admission_will_not_fit() {
    use crate::contract::{SpaceMemberSubject, SpaceMemberType};
    let record = |kind| SpaceMemberRecord {
        v: 1,
        space: "s".into(),
        record_type: kind,
        signer: "studio".into(),
        seq: 0,
        ts: 0,
        ext: serde_json::Map::new(),
        sig: String::new(),
        subject: SpaceMemberSubject {
            id: "mini".into(),
            key: "key".into(),
            sign_key: None,
            name: None,
            reach: None,
            kind: Some(SpaceMemberKind::Desktop),
        },
    };
    let mut held: Vec<_> = (0..1024)
        .map(|i| (format!("m{i:04}"), record(SpaceMemberType::Remove)))
        .collect();
    held.push(("admission".into(), record(SpaceMemberType::Desk)));
    let (kept, retired) =
        crate::remote::space_members::served(held, &std::collections::HashSet::new());
    assert_eq!(kept.len(), 1024);
    assert_eq!(retired.len(), 1);
    assert_eq!(retired[0].key, "key");
    assert_eq!(retired[0].id, "mini");
}

/// Saves `private` in `home`'s secret store as its window's pairing key with
/// `desk`, where a claim keeps it before it spends the invitation.
fn saved_pairing(home: &Harness, desk: &Harness, private: &[u8; 32]) {
    let pin: [u8; 32] = URL_SAFE_NO_PAD
        .decode(key(desk))
        .unwrap()
        .try_into()
        .unwrap();
    home.store
        .set(
            &format!("remote-client-{}", hash(&key(desk))),
            &serde_json::to_vec(&json!({"private": private, "desk": pin})).unwrap(),
        )
        .unwrap();
}
/// Waits for the session to say `wanted`.
async fn reaches(session: &mut client::Session, wanted: client::State) {
    let reached = tokio::time::timeout(ANSWER, session.state.wait_for(|now| *now == wanted))
        .await
        .map(|reached| reached.is_ok());
    let now = *session.state.borrow();
    assert_eq!(reached, Ok(true), "never {wanted:?}, still {now:?}");
}
/// The session gave up for good: its dialer has returned, and nothing will
/// dial that desk again from it.
async fn ended(session: &mut client::Session) {
    let gone = tokio::time::timeout(ANSWER, async {
        while session.state.changed().await.is_ok() {}
    })
    .await;
    assert!(
        gone.is_ok(),
        "still dialling: {:?}",
        *session.state.borrow()
    );
}

/// The real Space's case: studio's window started a pairing claim with the
/// mini and never finished it, so a pairing key for the mini sits in the
/// store that the mini holds no grant for. The mini joins the Space; the
/// window lists it as a member and opens it under the member key all the
/// same. A paired row is dialled with that saved key as before.
#[tokio::test]
async fn a_pairing_key_an_unfinished_claim_left_never_blocks_a_member_desks_window() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    founded(&studio);
    admit(&studio, &mini);
    hears(&mini, &studio);
    let (leftover, _) = sealed::keypair().unwrap();
    saved_pairing(&studio, &mini, &leftover);

    // As a paired row (desks.json), the saved key is what it dials with,
    // and the mini refuses it, as before.
    assert!(matches!(
        studio.remote.window_client().open(&at(&mini), None).await,
        Err(client::OpenError::Revoked)
    ));
    // As a member row, the member key opens it, and the window's session
    // stands.
    let member = studio.remote.window_client().member_row();
    assert!(member.open(&at(&mini), None).await.is_ok());
    let mut session = member.connect(&at(&mini));
    reaches(&mut session, client::State::Open).await;
}

/// The two rows are exclusive the other way too: a paired row with no key
/// saved for it is unpaired, final, and needs pairing again; it is never
/// opened under the member key, though that key would open the desk.
#[tokio::test]
async fn a_paired_row_with_no_saved_key_is_unpaired_and_never_opened_with_the_member_key() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    founded(&studio);
    admit(&studio, &mini);
    hears(&mini, &studio);
    let paired = studio.remote.window_client();
    assert!(matches!(
        paired.open(&at(&mini), None).await,
        Err(client::OpenError::Revoked)
    ));
    let mut session = paired.connect(&at(&mini));
    reaches(&mut session, client::State::Revoked).await;
    ended(&mut session).await;
    assert!(mini.remote.devices().is_empty(), "nothing was paired");
    // The member key would have opened it: only the member row uses it.
    let (_, hello) = seated(&mini, &private(&studio)).await.unwrap();
    assert!(can(&hello, "spaceMembers"));
    assert!(
        studio
            .remote
            .window_client()
            .member_row()
            .open(&at(&mini), None)
            .await
            .is_ok()
    );
}

/// Den joined through studio and dials the mini before the mini has heard
/// of the admission: refused, it keeps dialling slowly, and opens as soon
/// as the mini merges the list, with no restart.
#[tokio::test]
async fn a_member_dialled_before_it_heard_of_the_admission_opens_once_it_hears() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let den = Harness::new().await;
    founded(&studio);
    admit(&studio, &mini);
    admit(&studio, &den);
    assert!(den.remote.member(&key(&mini)).is_some());
    assert!(mini.remote.member(&key(&den)).is_none(), "not heard yet");

    let window = den.remote.window_client().member_row();
    assert!(matches!(
        window.open(&at(&mini), None).await,
        Err(client::OpenError::NotAdmitted)
    ));
    let mut session = window.connect(&at(&mini));
    // Refused, it says so, not that the desk is away, and waits to dial
    // again; it is not given up on.
    reaches(&mut session, client::State::NotAdmitted).await;
    assert_eq!(
        serde_json::to_value(client::State::NotAdmitted).unwrap(),
        "notAdmitted"
    );

    hears(&mini, &studio);
    assert!(mini.remote.member(&key(&den)).is_some());
    reaches(&mut session, client::State::Open).await;
}

/// A member desk that removed this desk says so as it refuses it: final,
/// never dialled again, and never with the pairing key saved beside it,
/// even one the desk would still let in.
#[tokio::test]
async fn a_member_that_removed_this_desk_stays_refused_and_no_other_key_is_tried() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    founded(&studio);
    admit(&studio, &mini);
    hears(&studio, &mini);
    // A pairing key the studio would still open as an owner device.
    let owner = studio.pair().await;
    saved_pairing(&mini, &studio, &owner.private);
    studio
        .remote
        .space_remove(&id(&mini), None, false, false)
        .unwrap();

    let window = mini.remote.window_client().member_row();
    let mut session = window.connect(&at(&studio));
    reaches(&mut session, client::State::Revoked).await;
    ended(&mut session).await;
    // The mini heard of its removal in the refusal, and left.
    until("the mini left the Space", || {
        crate::spaces::current(&mini.desk.log).is_none()
    })
    .await;
    // The saved key was never the way in: the member row does not fall
    // back to it, though a paired row would open with it.
    assert!(window.open(&at(&studio), None).await.is_err());
    assert!(
        client::Client::new(mini.store.clone())
            .open(&at(&studio), None)
            .await
            .is_ok()
    );
}

/// A paired row (desks.json) is dialled with its pairing key whether or not
/// the desk is also a member: its revocation is final as before, and the
/// member key is never tried for it. Only a member row uses that key.
#[tokio::test]
async fn a_paired_desk_whose_grant_was_revoked_stays_revoked_and_is_not_dialled_as_a_member() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    founded(&studio);
    admit(&studio, &mini);
    hears(&mini, &studio);
    add_owner(&studio, &mini).await;
    let paired = studio.remote.window_client();
    assert!(paired.open(&at(&mini), None).await.is_ok());
    mini.remote.revoke(&mini.remote.devices()[0].id).unwrap();

    let mut session = paired.connect(&at(&mini));
    reaches(&mut session, client::State::Revoked).await;
    ended(&mut session).await;
    // The desk is a member all the same, and its member row would open.
    assert!(
        studio
            .remote
            .window_client()
            .member_row()
            .open(&at(&mini), None)
            .await
            .is_ok()
    );
}

/// Two members of the Space go by one id, and this desk can reach only one
/// of them: neither is a desk its window opens, since a window goes by id.
#[tokio::test]
async fn members_sharing_an_id_are_neither_opened_when_only_one_can_be_reached() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let twin = Harness::new().await;
    let space = founded(&studio);
    admit(&studio, &mini);
    link(&studio, &mini, &space, true);
    let mut record = linked::records(&studio.desk.log)
        .into_iter()
        .find(|record| record.desk_id == id(&mini))
        .unwrap();
    record.endpoints = Some(crate::contract::LinkReach {
        url: Some(mini.endpoint()),
        public: None,
        relay: None,
    });
    linked::save(&studio.desk.log, &record).unwrap();
    let reachable = studio.remote.member_desks();
    assert!(reachable.iter().any(|desk| desk.desk_id == id(&mini)));
    // Another desk, with no address this desk knows, admitted under the same id.
    let mut subject = twin.remote.member_subject().unwrap();
    subject.id = id(&mini);
    studio.remote.admit_member(subject).unwrap();
    assert!(
        !studio
            .remote
            .member_desks()
            .iter()
            .any(|desk| desk.desk_id == id(&mini))
    );
}

#[tokio::test]
async fn a_reachable_member_sharing_this_desks_id_has_no_window_row() {
    let studio = Harness::new().await;
    let mini = Harness::new().await;
    let space = founded(&studio);
    let mut subject = mini.remote.member_subject().unwrap();
    subject.id = id(&studio);
    studio.remote.admit_member(subject).unwrap();
    link(&studio, &mini, &space, true);
    let mut record = linked::records(&studio.desk.log).remove(0);
    record.endpoints = Some(crate::contract::LinkReach {
        url: Some(mini.endpoint()),
        public: None,
        relay: None,
    });
    linked::save(&studio.desk.log, &record).unwrap();
    assert_eq!(studio.remote.member_reach(&key(&mini)), [mini.endpoint()]);
    assert!(studio.remote.member_desks().is_empty());
}
