//! Membership on the real sealed channel. Neither an owner pairing, a name,
//! nor a transport handshake is enough to exchange rosters.
use super::*;
use crate::linked;

async fn read(channel: &mut client::Connection) -> Value {
    let Message::Text(text) = channel.next().await.unwrap().unwrap() else {
        panic!("Expected a Space frame");
    };
    serde_json::from_str(&text).unwrap()
}

/// Peer for tests that speak raw federation commands after authenticating.
pub(super) async fn agree(channel: &mut client::Connection, log: &Log) {
    let space = crate::spaces::ensure(log).unwrap();
    channel
        .send(Message::text(json!({"space":space}).to_string()))
        .await
        .unwrap();
    assert!(read(channel).await.get("space").is_some());
    let joined = json!({"joined":space.id});
    channel
        .send(Message::text(joined.to_string()))
        .await
        .unwrap();
    assert_eq!(read(channel).await, joined);
}

#[tokio::test]
async fn an_owner_link_adopts_the_grouped_desk_in_either_direction() {
    for maker in [false, true] {
        let laptop = desk("clementine", "Clementine").await;
        let grizzly = desk("lou", "Lou").await;
        let (group, private) = if maker {
            (&laptop, &grizzly)
        } else {
            (&grizzly, &laptop)
        };
        let space = crate::spaces::rename(&group.log, "Studio").unwrap();
        connect(&laptop, &grizzly).await;
        assert!(crate::spaces::current(&private.log).is_none());
        let id = grizzly.remote.status_desktop_id();
        laptop
            .remote
            .link(&id, expected(&laptop, &grizzly))
            .await
            .unwrap();
        until("both rosters", || {
            knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
        })
        .await;
        assert_eq!(crate::spaces::current(&private.log).unwrap().id, space.id);
        assert!(linked::confirmed(
            &grizzly.log,
            &laptop.remote.status_desktop_id()
        ));
        assert!(linked::confirmed(&laptop.log, &id));
        crate::spaces::rename(&private.log, "Here").unwrap();
        assert!(linked::confirmed(&laptop.log, &id));
        laptop.remote.unlink(&id).await.unwrap();
        assert!(!linked::confirmed(&laptop.log, &id));
        assert_eq!(crate::spaces::current(&private.log).unwrap().id, space.id);
    }
}

#[tokio::test]
async fn relinking_a_desk_does_not_revive_orphaned_mail_or_grants() {
    use crate::contract::{InboxOutcome, InboxState};
    use crate::log::StreamId;
    use crate::store::inbox;

    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    connect(&laptop, &grizzly).await;
    let id = grizzly.remote.status_desktop_id();
    let peer = laptop.remote.status_desktop_id();
    let sender = format!("{peer}/clementine");
    let recipient = format!("{id}/lou");
    let link = || laptop.remote.link(&id, expected(&laptop, &grizzly));
    link().await.unwrap();
    until("both rosters", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
    grizzly.room.allow_sender("lou", &sender).unwrap();
    sent_across(&laptop.room, "clementine", "Lou", "Old project").await;
    let received = inbox::of(&grizzly.log, "lou").remove(0);
    let sent = inbox::of(&laptop.log, &recipient).remove(0);
    assert!(!received.held);
    laptop.remote.unlink(&id).await.unwrap();
    until("unlinked", || linked::record(&grizzly.log, &peer).is_none()).await;

    // An old restore brought the open items and Always back, but no desk_link.
    for (desk, item) in [(&grizzly, received), (&laptop, sent)] {
        assert_ne!(item.state, InboxState::Closed);
        desk.log
            .append(&StreamId::Inbox(item.to.clone()), &inbox::line(&item))
            .unwrap();
    }
    grizzly.room.allow_sender("lou", &sender).unwrap();
    assert_eq!(grizzly.room.inbox_unread("lou"), 0);
    link().await.unwrap();
    until("both rosters again", || {
        knows(&laptop, "Lou") && knows(&grizzly, "Clementine")
    })
    .await;
    for (desk, to) in [(&grizzly, "lou"), (&laptop, recipient.as_str())] {
        let item = inbox::of(&desk.log, to).remove(0);
        assert_eq!(item.state, InboxState::Closed);
        assert_eq!(item.outcome, Some(InboxOutcome::Dropped));
    }
    assert_eq!(grizzly.room.inbox_unread("lou"), 0);
    sent_across(&laptop.room, "clementine", "Lou", "New project").await;
    assert!(held_from_there(&grizzly, "lou", "New project"));
}

#[tokio::test]
async fn owner_grants_do_not_merge_spaces() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    let a = crate::spaces::ensure(&laptop.log).unwrap();
    let b = crate::spaces::ensure(&grizzly.log).unwrap();
    assert_eq!(a.name, b.name);
    connect(&laptop, &grizzly).await;
    assert_eq!(
        laptop
            .remote
            .link(
                &grizzly.remote.status_desktop_id(),
                expected(&laptop, &grizzly)
            )
            .await
            .unwrap_err(),
        linked::DIFFERENT_SPACES
    );
    assert_eq!(linked::records(&grizzly.log).len(), 0);
    assert_eq!(linked::records(&laptop.log).len(), 0);
}

#[tokio::test]
async fn opening_work_as_owner_keeps_it_out_of_personal_rosters_and_inboxes() {
    let studio = desk("ada", "Ada").await;
    let mini = desk("bob", "Bob").await;
    let server = desk("cleo", "Cleo").await;
    let work = desk("dan", "Dan").await;
    crate::spaces::rename(&work.log, "Work").unwrap();
    for (from, peer) in [(&mini, &studio), (&server, &studio), (&mini, &server)] {
        connect(from, peer).await;
        let id = peer.remote.status_desktop_id();
        from.remote.link(&id, expected(from, peer)).await.unwrap();
    }
    let personal = [
        (&studio, "ada", ["Bob", "Cleo"]),
        (&mini, "bob", ["Ada", "Cleo"]),
        (&server, "cleo", ["Ada", "Bob"]),
    ];
    until("all three Personal links carry both rosters", || {
        personal
            .iter()
            .all(|(desk, _, names)| given_to_the_window(desk) == (2, counted(names)))
    })
    .await;

    connect(&studio, &work).await;
    let client = client::Client::new(studio.store.clone());
    let mut owner = client.open(&paired(&studio), None).await.unwrap();
    let status = json!({"id":1,"cmd":"spaces.status","params":{}});
    owner.send(Message::text(status.to_string())).await.unwrap();
    assert_eq!(
        answered(&mut owner, 1).await.unwrap()["result"]["name"],
        "Work"
    );
    let work_id = work.remote.status_desktop_id();
    let error = studio
        .remote
        .link(&work_id, expected(&studio, &work))
        .await
        .unwrap_err();
    assert_eq!(error, linked::DIFFERENT_SPACES);

    assert_eq!(given_to_the_window(&work), (0, counted(&[])));
    assert!(listed(&work, "dan").await.is_empty());
    let space = crate::spaces::current(&studio.log).unwrap();
    assert_eq!(space.name, "Personal");
    for (desk, persona, names) in personal {
        assert_eq!(crate::spaces::current(&desk.log).unwrap(), space);
        assert_eq!(given_to_the_window(desk), (2, counted(&names)));
        assert_eq!(listed(desk, persona).await, counted(&names));
        let id = desk.remote.status_desktop_id();
        for (sender, from, to) in [
            (desk, persona, format!("{work_id}/dan")),
            (&work, "dan", format!("{id}/{persona}")),
        ] {
            let item = json!({"to":[to], "title":"Across Spaces", "message":"Check them."});
            let error = TeammateTools::new(&sender.room, from)
                .call("send", &item)
                .await
                .unwrap_err();
            assert!(error.contains("not linked"), "{error}");
        }
    }

    sent_across(&mini.room, "bob", "Cleo", "Direct").await;
    assert!(held_from_there(&server, "cleo", "Direct"));
    for (desk, persona) in [(&studio, "ada"), (&work, "dan")] {
        assert_eq!(items_called(desk, persona, "Direct"), 0);
        assert_eq!(
            crate::paths::linked_inboxes(desk.log.root()),
            Vec::<String>::new()
        );
    }
}

#[tokio::test]
async fn an_authenticated_transport_without_a_space_cannot_open_a_roster() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    connect(&laptop, &grizzly).await;
    let id = laptop.remote.status_desktop_id();
    let (own, _) = laptop.remote.noise_keys().unwrap();
    grizzly
        .remote
        .accept_link(
            &id,
            "Laptop",
            &desk_key(&laptop),
            Some(crate::remote::floor::GENERATION),
            Some(expected(&laptop, &grizzly)),
        )
        .await
        .unwrap();
    let client = client::Client::new(laptop.store.clone());
    for frame in [
        json!({"id":1,"cmd":"federation.roster","params":{"teammates":[]}}),
        json!({"space":{"id":"not-a-uuid","name":"Studio"}}),
    ] {
        let (mut channel, _) = client
            .link(
                &paired(&laptop),
                &own,
                &id,
                crate::remote::floor::GENERATION,
            )
            .await
            .unwrap();
        channel
            .send(Message::text(frame.to_string()))
            .await
            .unwrap();
        while let Some(Ok(Message::Text(frame))) = channel.next().await {
            assert_eq!(
                serde_json::from_str::<Value>(&frame).unwrap(),
                json!({"space":null,"members":true,"membersV2":true})
            );
        }
        assert!(crate::spaces::current(&grizzly.log).is_none());
        assert!(!linked::confirmed(&grizzly.log, &id));
        assert!(!grizzly.room.links().is_open(&id));
    }
}

#[tokio::test]
async fn a_wrong_ack_does_not_confirm_a_peer_even_when_its_offer_matched() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    connect(&laptop, &grizzly).await;
    let id = laptop.remote.status_desktop_id();
    let (own, _) = laptop.remote.noise_keys().unwrap();
    let space = crate::spaces::ensure(&grizzly.log).unwrap();
    crate::spaces::join(&laptop.log, &space).unwrap();
    grizzly
        .remote
        .accept_link(
            &id,
            "Laptop",
            &desk_key(&laptop),
            Some(crate::remote::floor::GENERATION),
            Some(expected(&laptop, &grizzly)),
        )
        .await
        .unwrap();
    let (mut channel, _) = client::Client::new(laptop.store.clone())
        .link(
            &paired(&laptop),
            &own,
            &id,
            crate::remote::floor::GENERATION,
        )
        .await
        .unwrap();
    channel
        .send(Message::text(json!({"space":space}).to_string()))
        .await
        .unwrap();
    assert_eq!(read(&mut channel).await["space"]["id"], space.id);
    assert_eq!(read(&mut channel).await["joined"], space.id);
    assert!(!linked::confirmed(&grizzly.log, &id));
    channel
        .send(Message::text(json!({"joined":"wrong"}).to_string()))
        .await
        .unwrap();
    assert!(!matches!(channel.next().await, Some(Ok(Message::Text(_)))));
    assert!(!linked::confirmed(&grizzly.log, &id));
    assert!(!grizzly.room.links().is_open(&id));
}

#[test]
fn a_link_requires_both_memberships_even_when_ungrouped() {
    let command = |expected: Value| {
        serde_json::from_value::<crate::contract::Command>(json!({
            "cmd":"desks.link","params":{"deskId":"other","key":"a-key", "expected":expected}
        }))
    };
    assert!(command(json!({"local":null,"peer":null})).is_ok());
    assert!(command(json!({"local":null})).is_err());
    assert!(command(json!({"peer":null})).is_err());
    assert!(command(Value::Null).is_err());
}

#[tokio::test]
async fn a_stale_owner_confirmation_cannot_join_either_desk_to_a_new_space() {
    for local in [false, true] {
        let laptop = desk("clementine", "Clementine").await;
        let grizzly = desk("lou", "Lou").await;
        connect(&laptop, &grizzly).await;
        let confirmed = expected(&laptop, &grizzly);
        let (changed, private) = if local {
            (&laptop, &grizzly)
        } else {
            (&grizzly, &laptop)
        };
        let work = crate::spaces::rename(&changed.log, "Work").unwrap();
        let id = grizzly.remote.status_desktop_id();
        let error = laptop.remote.link(&id, confirmed).await.unwrap_err();
        assert!(error.contains("Space changed"), "{error}");
        assert_eq!(linked::records(&laptop.log), Vec::<linked::Record>::new());
        assert_eq!(linked::records(&grizzly.log), Vec::<linked::Record>::new());
        assert!(crate::spaces::current(&private.log).is_none());
        assert_eq!(crate::spaces::current(&changed.log).unwrap(), work);
    }
}

#[tokio::test]
async fn a_pending_owner_link_rechecks_the_sealed_offer_before_adoption() {
    let laptop = desk("clementine", "Clementine").await;
    let grizzly = desk("lou", "Lou").await;
    connect(&laptop, &grizzly).await;
    let id = laptop.remote.status_desktop_id();
    let (own, _) = laptop.remote.noise_keys().unwrap();
    let key = desk_key(&laptop);
    assert!(
        grizzly
            .remote
            .accept_link(
                &id,
                "Laptop",
                &key,
                Some(crate::remote::floor::GENERATION),
                None
            )
            .await
            .is_err()
    );
    grizzly
        .remote
        .accept_link(
            &id,
            "Laptop",
            &key,
            Some(crate::remote::floor::GENERATION),
            Some(expected(&laptop, &grizzly)),
        )
        .await
        .unwrap();
    let work = crate::spaces::rename(&laptop.log, "Work").unwrap();
    let (mut channel, _) = client::Client::new(laptop.store.clone())
        .link(
            &paired(&laptop),
            &own,
            &id,
            crate::remote::floor::GENERATION,
        )
        .await
        .unwrap();
    channel
        .send(Message::text(json!({"space":work}).to_string()))
        .await
        .unwrap();
    while let Some(Ok(Message::Text(frame))) = channel.next().await {
        assert_eq!(
            serde_json::from_str::<Value>(&frame).unwrap(),
            json!({"space":null,"members":true,"membersV2":true})
        );
    }
    assert!(crate::spaces::current(&grizzly.log).is_none());
    assert!(!linked::confirmed(&grizzly.log, &id));
    assert!(!grizzly.room.links().is_open(&id));
}
