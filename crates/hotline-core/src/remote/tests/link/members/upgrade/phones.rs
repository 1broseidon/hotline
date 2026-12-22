//! The phones of a person who comes from 0.52: chosen beside the computers,
//! they are in the Space with nothing scanned, over the pairings 0.52 left.
use super::*;
use crate::credentials::SecretStore;

/// A phone: one key for every desk, as the app keeps it.
struct Handset {
    private: [u8; 32],
    key: String,
}

impl Handset {
    fn new() -> Self {
        let (private, public) = sealed::keypair().unwrap();
        Self {
            private,
            key: URL_SAFE_NO_PAD.encode(public),
        }
    }

    /// Pairs with `desk` as an owner's phone did on 0.52, which kept no kind.
    /// One whose person allowed notifications has said where they go.
    async fn paired_on_052(&self, desk: &Linked, notified: bool) -> String {
        let invitation = desk.remote.pairing_as(DeviceRole::Owner, None).unwrap();
        let claim = json!({"secret": invitation.payload.secret, "name": "iPhone"});
        client::claim_as(&invitation.payload, &self.private, &claim)
            .await
            .unwrap();
        let mut state = lock(&desk.remote.state);
        let grant = state.saved.grants.last_mut().unwrap();
        assert_eq!(grant.device.public_key.as_ref(), Some(&self.key));
        assert_eq!(grant.device.kind, None);
        grant.push = notified.then(|| PushTarget {
            token: "ExponentPushToken[phone]".into(),
            platform: "ios".into(),
        });
        grant.device.id.clone()
    }

    /// Opens `desk`, and what its hello says this phone may do there.
    async fn opens(&self, desk: &Linked) -> Option<(client::Connection, Vec<String>)> {
        let door = link_door(desk);
        let store = Arc::new(MemoryStore::default());
        let at = URL_SAFE_NO_PAD.decode(&door.desk_key).unwrap();
        let identity = json!({"private": self.private, "desk": at}).to_string();
        let slot = format!("remote-client-{}", hash(&door.desk_key));
        store.set(&slot, identity.as_bytes()).unwrap();
        let mut seat = client::Client::new(store).open(&door, None).await.ok()?;
        let hello = seat.next().await?.ok()?.into_text().unwrap();
        let hello: Value = serde_json::from_str(&hello).unwrap();
        let can = hello["capabilities"].as_array().unwrap().iter();
        let can = can.map(|one| one.as_str().unwrap().to_owned()).collect();
        Some((seat, can))
    }

    async fn is_the_spaces_at(&self, desk: &Linked) -> bool {
        self.opens(desk).await.is_some_and(|(_, can)| {
            can.iter().any(|one| one == "spaceMembers") && !can.iter().any(|one| one == "deskLinks")
        })
    }
}

fn phones_of(desk: &Linked) -> Vec<String> {
    let answer = desk.remote.members_answer();
    let devices = answer.map(|answer| answer.members.devices);
    devices
        .unwrap_or_default()
        .into_iter()
        .map(|d| d.key)
        .collect()
}

fn offered(desk: &Linked) -> Vec<(String, bool, bool)> {
    let phones = desk.remote.phones_to_bring().unwrap().into_iter();
    phones.map(|one| (one.id, one.sure, one.coming)).collect()
}

fn ask_of(desk: &Linked) -> DeskRef {
    let ask = asks(desk).remove(0);
    DeskRef {
        desk_id: ask.desk_id,
        key: ask.key,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_from_052_is_in_the_space_with_nothing_scanned() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    paired_on_052(&studio, &powerhouse).await;
    let (phone, tablet) = (Handset::new(), Handset::new());
    let here = phone.paired_on_052(&studio, true).await;
    phone.paired_on_052(&powerhouse, true).await;
    let quiet = tablet.paired_on_052(&studio, false).await;
    let space = updated(&studio, false, "Studio");
    updated(&powerhouse, true, "Powerhouse");
    // Nothing is taken for a phone that has not shown it is one.
    assert_eq!(
        offered(&studio),
        [(here.clone(), true, false), (quiet.clone(), false, false)]
    );
    let (mut before, can) = phone.opens(&powerhouse).await.unwrap();
    assert!(can.iter().any(|one| one == "deskLinks"), "{can:?}");

    studio
        .remote
        .space_phones(&space.id, std::slice::from_ref(&here))
        .unwrap();
    // Alone in its Space the desk may still go into another's, so it waits.
    assert_eq!(phones_of(&studio), [] as [String; 0]);
    assert!(crate::spaces::may_move(&studio.log, false).unwrap());
    assert!(offered(&studio)[0].2, "and the window is told that it does");

    studio
        .remote
        .space_bring(&space.id, &[as_a(Server, &powerhouse)])
        .unwrap();
    all_in(&[&studio, &powerhouse]).await;
    until("both desks list the phone", || {
        [&studio, &powerhouse]
            .iter()
            .all(|desk| phones_of(desk) == [phone.key.clone()])
    })
    .await;
    // What it had open under the old pairing ends, and it comes back as the
    // Space's phone, on the server that was never told it is a phone too.
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(Ok(_)) = before.next().await {}
    })
    .await
    .expect("its old seat closes");
    for desk in [&studio, &powerhouse] {
        assert!(phone.is_the_spaces_at(desk).await);
        assert_eq!(desk.remote.work_phones(), ["ExponentPushToken[phone]"]);
    }
    let (mut seat, _) = phone.opens(&powerhouse).await.unwrap();
    let ask = json!({"id": 1, "cmd": "spaces.members", "params": {}});
    seat.send(Message::text(ask.to_string())).await.unwrap();
    let list = answered(&mut seat, 1).await.unwrap();
    assert_eq!(list["result"]["devices"][0]["key"], phone.key, "{list}");

    // The one left out keeps what it had, and can be added later.
    assert_eq!(offered(&studio), [(quiet.clone(), false, false)]);
    let (_, can) = tablet.opens(&studio).await.unwrap();
    assert!(can.iter().any(|one| one == "deskLinks"), "{can:?}");
    studio.remote.space_phones(&space.id, &[quiet]).unwrap();
    assert!(phones_of(&studio).contains(&tablet.key), "at once, by now");
    assert!(tablet.is_the_spaces_at(&studio).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_desktop_brings_its_phones_with_its_yes_and_no_older_choice() {
    let studio = desk("ada", "Ada").await;
    let mini = desk("bob", "Bob").await;
    paired_on_052(&studio, &mini).await;
    let (phone, lost) = (Handset::new(), Handset::new());
    let phone_id = phone.paired_on_052(&mini, true).await;
    let lost_id = lost.paired_on_052(&mini, true).await;
    let space = updated(&studio, false, "Studio");
    let own = updated(&mini, false, "Mini");
    mini.remote
        .space_phones(&own.id, std::slice::from_ref(&lost_id))
        .unwrap();
    let bring = [as_a(Desktop, &mini)];
    studio.remote.space_bring(&space.id, &bring).unwrap();
    until("the mini shows the ask", || asks(&mini).len() == 1).await;
    // The studio's own pairing here is the one that asks, so no phone.
    let ids: Vec<String> = offered(&mini).into_iter().map(|one| one.0).collect();
    assert_eq!(ids, [phone_id.clone(), lost_id.clone()]);
    // A yes that comes to nothing leaves what was chosen here as it was.
    let nowhere = mini
        .remote
        .space_answer(
            &ask_of(&mini),
            &own.id,
            true,
            std::slice::from_ref(&phone_id),
        )
        .await;
    assert!(nowhere.is_err());
    let waits: Vec<String> = (offered(&mini).into_iter())
        .filter_map(|one| one.2.then_some(one.0))
        .collect();
    assert_eq!(waits, [lost_id]);
    mini.remote
        .space_answer(&ask_of(&mini), &space.id, true, &[phone_id])
        .await
        .unwrap();
    all_in(&[&studio, &mini]).await;
    mini.remote.admit_waiting_phones().unwrap();
    until("the studio lists the phone", || {
        phones_of(&studio) == [phone.key.clone()]
    })
    .await;
    // The studio never met this phone, and opens for it by the list.
    assert!(phone.is_the_spaces_at(&studio).await);
    assert!(lost.opens(&studio).await.is_none());
    assert!(offered(&mini).iter().all(|one| !one.2));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_removed_or_revoked_is_not_brought_back_by_an_older_choice() {
    let studio = desk("ada", "Ada").await;
    let mini = desk("bob", "Bob").await;
    let powerhouse = server("cleo", "Cleo").await;
    paired_on_052(&studio, &powerhouse).await;
    paired_on_052(&studio, &mini).await;
    let phone = Handset::new();
    let here = phone.paired_on_052(&studio, true).await;
    let there = phone.paired_on_052(&mini, true).await;
    let space = updated(&studio, false, "Studio");
    updated(&powerhouse, true, "Powerhouse");
    updated(&mini, false, "Mini");
    studio
        .remote
        .space_bring(&space.id, &[as_a(Server, &powerhouse)])
        .unwrap();
    all_in(&[&studio, &powerhouse]).await;
    studio.remote.space_phones(&space.id, &[here]).unwrap();
    let (_, change) = studio.remote.remove_member(&phone.key, false).unwrap();
    studio.remote.members_changed(&change);

    // The mini heard nothing of that, and still holds the pairing.
    let bring = [as_a(Desktop, &mini)];
    studio.remote.space_bring(&space.id, &bring).unwrap();
    until("the mini shows the ask", || asks(&mini).len() == 1).await;
    mini.remote
        .space_answer(
            &ask_of(&mini),
            &space.id,
            true,
            std::slice::from_ref(&there),
        )
        .await
        .unwrap();
    all_in(&[&studio, &mini, &powerhouse]).await;
    mini.remote.admit_waiting_phones().unwrap();
    assert_eq!(phones_of(&mini), [] as [String; 0]);
    assert_eq!(offered(&mini), [], "nor is it offered");
    mini.remote
        .space_phones(&space.id, &[there])
        .expect_err("nor taken where it is named all the same");
    assert!(phone.opens(&studio).await.is_none());

    // Revoked between the choice and the signature: the refusal stands.
    let other = Handset::new();
    let id = other.paired_on_052(&studio, true).await;
    {
        let mut state = lock(&studio.remote.state);
        state.saved.grants.last_mut().unwrap().joins_space = Some(space.id.clone());
        state.saved.space_phone_revoked.insert(other.key.clone());
    }
    studio.remote.admit_waiting_phones().unwrap();
    assert_eq!(phones_of(&studio), [] as [String; 0]);
    assert!(offered(&studio).iter().all(|one| one.0 != id));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_the_desks_own_person_adds_a_phone_and_never_a_computer() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    paired_on_052(&studio, &powerhouse).await;
    connect(&powerhouse, &studio).await;
    let phone = Handset::new();
    let here = phone.paired_on_052(&studio, true).await;
    let space = updated(&studio, false, "Studio");
    let given = updated(&powerhouse, true, "Powerhouse");
    // Not over any seat from another device.
    for kind in [None, Some(PairKind::Phone), Some(PairKind::Desktop)] {
        lock(&studio.remote.state)
            .saved
            .grants
            .last_mut()
            .unwrap()
            .device
            .kind = kind;
        let (mut seat, _) = phone.opens(&studio).await.unwrap();
        let params = json!({"id": space.id, "phones": [here]});
        let frame = json!({"id": 1, "cmd": "spaces.phones", "params": params});
        seat.send(Message::text(frame.to_string())).await.unwrap();
        assert_eq!(answered(&mut seat, 1).await.unwrap()["ok"], false);
    }
    // It is a desktop's pairing by now, as the other one there is.
    let grants = lock(&studio.remote.state).saved.grants.clone();
    for grant in grants {
        let id = std::slice::from_ref(&grant.device.id);
        assert!(studio.remote.space_phones(&space.id, id).is_err());
    }
    let refused = powerhouse.remote.space_phones(&given.id, &[]);
    assert!(refused.is_err(), "a server adds nobody");
    assert!(
        studio.remote.space_phones(&given.id, &[]).is_err(),
        "a choice is for the Space that was shown"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pairing_tied_to_a_member_is_never_seated_by_its_own_key() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    paired_on_052(&studio, &powerhouse).await;
    let phone = Handset::new();
    let here = phone.paired_on_052(&studio, true).await;
    let space = updated(&studio, false, "Studio");
    updated(&powerhouse, true, "Powerhouse");
    studio
        .remote
        .space_bring(&space.id, &[as_a(Server, &powerhouse)])
        .unwrap();
    all_in(&[&studio, &powerhouse]).await;
    studio.remote.space_phones(&space.id, &[here]).unwrap();
    assert!(phone.is_the_spaces_at(&studio).await);
    // A computer's pairing ticked by mistake, that its desk then joined over.
    lock(&studio.remote.state)
        .saved
        .grants
        .last_mut()
        .unwrap()
        .member = Some(desk_key(&powerhouse));
    assert!(!phone.is_the_spaces_at(&studio).await);
    assert_eq!(studio.remote.work_phones(), [] as [String; 0]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phones_wait_ends_when_the_desk_leaves_that_space() {
    let studio = desk("ada", "Ada").await;
    let phone = Handset::new();
    let here = phone.paired_on_052(&studio, true).await;
    let space = updated(&studio, false, "Studio");
    studio.remote.space_phones(&space.id, &[here]).unwrap();
    assert!(offered(&studio)[0].2);
    studio.remote.space_leave(&space.id).await.unwrap();
    assert!(!offered(&studio)[0].2);
    let grants = lock(&studio.remote.state).saved.grants.clone();
    assert!(grants.iter().all(|grant| grant.joins_space.is_none()));
}
