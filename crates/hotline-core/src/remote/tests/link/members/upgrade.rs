//! The computers of a person who comes from 0.52, which had no Spaces: one
//! yes on a desktop brings each into its Space, over the pairings and beside
//! the links 0.52 left.
use super::*;
use crate::contract::{
    DeskRef, Space, SpaceAsk, SpaceBring, SpaceComing, SpaceComingState, SpaceMemberKind::*,
};
use crate::remote::coming::Joins;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// `desk` as its first start on this version left it.
fn updated(desk: &Linked, server: bool, name: &str) -> Space {
    crate::spaces::bootstrap(&desk.log, server, true, name).unwrap();
    desk.remote.ensure_solo_root().unwrap();
    crate::spaces::stored(&desk.log).unwrap().unwrap()
}

/// `maker`'s window owns `other` under a pairing from before kinds.
async fn paired_on_052(maker: &Linked, other: &Linked) {
    connect(maker, other).await;
    let mut state = lock(&other.remote.state);
    for grant in &mut state.saved.grants {
        grant.device.kind = None;
        grant.device.name = format!("Hotline on {}", grant.device.name);
    }
}

/// The two are linked as 0.52 kept it: no Space, and no key on the desk
/// that dials.
fn linked_on_052(maker: &Linked, other: &Linked) {
    for (here, there, dials) in [(maker, other, true), (other, maker, false)] {
        let record = linked::Record {
            space: None,
            ..link_record(&id(there), dials, (!dials).then(|| desk_key(there)), None)
        };
        linked::save(&here.log, &record).unwrap();
    }
}

fn as_a(kind: SpaceMemberKind, desk: &Linked) -> SpaceBring {
    SpaceBring {
        desk: DeskRef {
            desk_id: id(desk),
            key: desk_key(desk),
        },
        kind,
    }
}

fn coming(desk: &Linked) -> Vec<SpaceComing> {
    desk.remote.coming_and_asks().unwrap().0
}

fn asks(desk: &Linked) -> Vec<SpaceAsk> {
    desk.remote.coming_and_asks().unwrap().1
}

fn space_of(desk: &Linked) -> Space {
    crate::spaces::stored(&desk.log).unwrap().unwrap()
}

fn window_of(desk: &Linked) -> String {
    lock(&desk.remote.state).saved.grants[0]
        .device
        .public_key
        .clone()
        .unwrap()
}

/// What `desk` asks when it brings another in.
fn asking(desk: &Linked) -> SpaceAsk {
    SpaceAsk {
        desk_id: id(desk),
        name: "Studio".into(),
        key: desk_key(desk),
        space: space_of(desk),
    }
}

async fn all_in(desks: &[&Linked]) {
    let list = keys(desks);
    until("every computer is in the one list", || {
        desks
            .iter()
            .all(|desk| members_of(desk) == list && space_of(desk) == space_of(desks[0]))
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_yes_brings_in_used_servers_and_their_old_links_work_again() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    let beastie = server("cleo", "Cleo").await;
    paired_on_052(&studio, &powerhouse).await;
    paired_on_052(&studio, &beastie).await;
    paired_on_052(&powerhouse, &beastie).await;
    linked_on_052(&studio, &powerhouse);
    linked_on_052(&powerhouse, &beastie);
    // A desktop that never turned on connections went by a new id each start,
    // so a server holds the one computer under ids it no longer has.
    for (here, there) in [(&powerhouse, &studio), (&beastie, &powerhouse)] {
        linked::remove(&here.log, &id(there)).unwrap();
        for _ in 0..2 {
            let before = uuid::Uuid::new_v4().to_string();
            let record = linked::Record {
                space: None,
                ..link_record(&before, false, Some(desk_key(there)), None)
            };
            linked::save(&here.log, &record).unwrap();
        }
    }
    // One of another computer, which is not coming, is the person's to end.
    let other = uuid::Uuid::new_v4().to_string();
    let record = linked::Record {
        space: None,
        ..link_record(&other, false, Some(URL_SAFE_NO_PAD.encode([9; 32])), None)
    };
    linked::save(&powerhouse.log, &record).unwrap();
    let space = updated(&studio, false, "Studio");
    let given = updated(&powerhouse, true, "Powerhouse");
    updated(&beastie, true, "Beastie");
    assert_ne!(space.id, given.id);
    assert!(
        members_of(&studio).is_none(),
        "nothing joins before the yes"
    );

    studio
        .remote
        .space_bring(
            &space.id,
            &[as_a(Server, &powerhouse), as_a(Server, &beastie)],
        )
        .unwrap();
    all_in(&[&studio, &powerhouse, &beastie]).await;
    until("nobody is waited for", || coming(&studio).is_empty()).await;
    let (s, p, b) = (id(&studio), id(&powerhouse), id(&beastie));
    until("every old link carries teammates again", || {
        knows_on(&studio, &p, "Bob")
            && knows_on(&powerhouse, &s, "Ada")
            && knows_on(&powerhouse, &b, "Cleo")
            && knows_on(&beastie, &p, "Bob")
    })
    .await;
    assert!(linked::record(&powerhouse.log, &other).is_some());
    for (desk, links) in [(&powerhouse, 3), (&beastie, 2)] {
        assert_eq!(linked::records(&desk.log).len(), links, "one a computer");
    }
    // The pairing it was asked over is the member's now, and no owner moves
    // that server again.
    assert_eq!(tied(&powerhouse), [desk_key(&studio)]);
    assert!(!crate::spaces::may_move(&powerhouse.log, true).unwrap());
    let setup = crate::spaces::setup(&studio.log, None, None).unwrap();
    assert_eq!(setup["upgraded"], false, "the yes confirms the Space");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_desktop_goes_nowhere_until_its_own_person_says_yes() {
    let studio = desk("ada", "Ada").await;
    let mini = desk("bob", "Bob").await;
    paired_on_052(&studio, &mini).await;
    let space = updated(&studio, false, "Studio");
    let own = updated(&mini, false, "Mini");
    let bring = [as_a(Desktop, &mini)];
    studio.remote.space_bring(&space.id, &bring).unwrap();
    until("the mini shows the ask", || asks(&mini).len() == 1).await;
    until("the studio says it waits for a yes", || {
        coming(&studio)
            .first()
            .is_some_and(|one| one.state == SpaceComingState::Asked)
    })
    .await;
    let ask = asks(&mini).remove(0);
    assert_eq!(ask.name, "Laptop", "named as the mini knows that pairing");
    assert_eq!(space_of(&mini), own);
    let from = DeskRef {
        desk_id: ask.desk_id,
        key: ask.key,
    };
    let stale = mini.remote.space_answer(&from, &own.id, true, &[]).await;
    assert!(stale.is_err(), "a yes is to the Space that was shown");

    mini.remote
        .space_answer(&from, &space.id, false, &[])
        .await
        .unwrap();
    until("the no is heard", || coming(&studio).is_empty()).await;
    assert_eq!(space_of(&mini), own);
    assert_eq!(asks(&mini), [] as [SpaceAsk; 0]);

    // Chosen again on the studio, it is a new question.
    studio.remote.space_bring(&space.id, &bring).unwrap();
    until("it is asked again", || asks(&mini).len() == 1).await;
    mini.remote
        .space_answer(&from, &space.id, true, &[])
        .await
        .unwrap();
    all_in(&[&studio, &mini]).await;
}

/// A desktop app before 0.53 named itself "Hotline on <host>" where it
/// paired, and on a Mac and on Windows only "Hotline desktop".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_desktop_that_asked_goes_by_its_own_name_once_it_is_in() {
    // As a record about the desk names it: plain, and cut where a long host
    // name, such as a hosted runner's, is longer than a record carries.
    let host = crate::linked::plain(&crate::remote::desktop_name(), 48);
    for (paired_as, asks_as, goes_by) in [
        ("Hotline on Laptop", "Laptop", "Laptop"),
        ("Hotline desktop", "Hotline desktop", host.as_str()),
    ] {
        let studio = desk("ada", "Ada").await;
        let mini = desk("bob", "Bob").await;
        paired_on_052(&studio, &mini).await;
        lock(&mini.remote.state).saved.grants[0].device.name = paired_as.into();
        let space = updated(&studio, false, "Studio");
        updated(&mini, false, "Mini");
        assert!(
            mini.remote.phones_to_bring().unwrap().is_empty(),
            "{paired_as} is offered as a phone"
        );
        studio
            .remote
            .space_bring(&space.id, &[as_a(Desktop, &mini)])
            .unwrap();
        until("the mini shows the ask", || asks(&mini).len() == 1).await;
        let ask = asks(&mini).remove(0);
        assert_eq!(ask.name, asks_as);
        let from = DeskRef {
            desk_id: ask.desk_id,
            key: ask.key,
        };
        mini.remote
            .space_answer(&from, &space.id, true, &[])
            .await
            .unwrap();
        all_in(&[&studio, &mini]).await;
        until("the mini calls the studio by its own name", || {
            linked::record(&mini.log, &id(&studio)).is_some_and(|link| link.name == goes_by)
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_desktops_told_to_bring_each_other_ask_once_and_meet() {
    let studio = desk("ada", "Ada").await;
    let mini = desk("bob", "Bob").await;
    paired_on_052(&studio, &mini).await;
    paired_on_052(&mini, &studio).await;
    let (s, m) = (
        updated(&studio, false, "Studio"),
        updated(&mini, false, "Mini"),
    );
    studio
        .remote
        .space_bring(&s.id, &[as_a(Desktop, &mini)])
        .unwrap();
    mini.remote
        .space_bring(&m.id, &[as_a(Desktop, &studio)])
        .unwrap();
    let (host, guest) = if id(&studio) < id(&mini) {
        (&studio, &mini)
    } else {
        (&mini, &studio)
    };
    until("one of them is asked", || asks(guest).len() == 1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(asks(host), [] as [SpaceAsk; 0]);
    let from = DeskRef {
        desk_id: id(host),
        key: desk_key(host),
    };
    guest
        .remote
        .space_answer(&from, &space_of(host).id, true, &[])
        .await
        .unwrap();
    all_in(&[host, guest]).await;
    assert_eq!(coming(guest), [] as [SpaceComing; 0]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_on_an_older_version_is_waited_for_and_joins_once_updated() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    paired_on_052(&studio, &powerhouse).await;
    let space = updated(&studio, false, "Studio");
    let own = updated(&powerhouse, true, "Powerhouse");
    let now = powerhouse.remote.generation();
    powerhouse.remote.speak_as(52);
    studio
        .remote
        .space_bring(&space.id, &[as_a(Server, &powerhouse)])
        .unwrap();
    until("it is shown as older, with its version", || {
        coming(&studio).first().is_some_and(|one| {
            one.state == SpaceComingState::Update
                && one.version.as_deref() == Some(env!("CARGO_PKG_VERSION"))
        })
    })
    .await;
    assert_eq!(space_of(&powerhouse), own);
    // The Space's own list says it is on its way, and holds it as no member.
    let list = studio.remote.space_members_served().unwrap();
    assert_eq!(list.joining, [as_a(Server, &powerhouse).desk]);
    assert_eq!(list.members.desks.len(), 1);
    // It updates, which ends the seat this was heard on.
    powerhouse.remote.speak_as(now);
    {
        let mut state = lock(&powerhouse.remote.state);
        let fresh = state.cancel.child_token();
        for seat in state.devices.values_mut() {
            std::mem::replace(seat, fresh.child_token()).cancel();
        }
    }
    all_in(&[&studio, &powerhouse]).await;
    until("it is a member and no longer on its way", || {
        let list = studio.remote.space_members_served().unwrap();
        list.joining.is_empty() && list.members.desks.len() == 2
    })
    .await;
    // Both desks give the one order: as each came in.
    for desk in [&studio, &powerhouse] {
        let desks = desk.remote.space_members_served().unwrap().members.desks;
        let ids: Vec<_> = desks.into_iter().map(|desk| desk.desk_id).collect();
        assert_eq!(ids, [id(&studio), id(&powerhouse)]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pairing_ended_after_it_asked_moves_nothing() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    paired_on_052(&studio, &powerhouse).await;
    let space = updated(&studio, false, "Studio");
    let own = updated(&powerhouse, true, "Powerhouse");
    let list = members_of(&powerhouse);
    let window = window_of(&powerhouse);
    let joins = powerhouse
        .remote
        .asked_to_join(asking(&studio), &window, studio.remote.generation())
        .await;
    assert_eq!(joins, Ok(Joins::Joining));
    assert_eq!(space_of(&powerhouse), own, "agreeing alone moves nothing");
    let device = lock(&powerhouse.remote.state).saved.grants[0]
        .device
        .id
        .clone();
    powerhouse.remote.revoke(&device).unwrap();
    let ended = CancellationToken::new();
    let moved = powerhouse.remote.move_over(
        &id(&studio),
        &desk_key(&studio),
        &window,
        Some(&space),
        &ended,
    );
    assert!(moved.is_err());
    // Nor by the link itself, which that desk's own key does open.
    let record = linked::Record {
        space: Some(linked::SpaceBinding::Owner(crate::contract::LinkSpaces {
            local: Some(space.id.clone()),
            peer: None,
        })),
        ..link_record(&id(&powerhouse), true, Some(desk_key(&powerhouse)), None)
    };
    linked::save(&studio.log, &record).unwrap();
    studio.remote.restore_links();
    until("the link was tried, and not agreed", || {
        let link = studio.remote.desk_link(&id(&powerhouse)).unwrap();
        link.error.is_some()
    })
    .await;
    assert_eq!(space_of(&powerhouse), own);
    assert_eq!(members_of(&powerhouse), list);
}

/// The other half: the pairing ends once this desk has moved and before the
/// other hands it its list. What is checked is what every join commits after.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pairing_ended_while_it_moves_joins_nothing() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    paired_on_052(&studio, &powerhouse).await;
    let space = updated(&studio, false, "Studio");
    updated(&powerhouse, true, "Powerhouse");
    let (s, key, window) = (id(&studio), desk_key(&studio), window_of(&powerhouse));
    let remote = &powerhouse.remote;
    remote
        .asked_to_join(asking(&studio), &window, studio.remote.generation())
        .await
        .unwrap();
    let ended = CancellationToken::new();
    remote
        .move_over(&s, &key, &window, Some(&space), &ended)
        .unwrap();
    let joins = || {
        let keys = remote.noise_keys().unwrap();
        let state = lock(&remote.state);
        remote.recheck_join_or_admit(
            &state.saved,
            &keys,
            &state.saved.desktop_id,
            &s,
            &key,
            &space,
            true,
            &ended,
            None,
        )
    };
    assert_eq!(joins(), Ok(()));
    let ask = linked::record(&powerhouse.log, &s).unwrap();
    linked::update(&powerhouse.log, &s, |record| {
        if let Some(linked::SpaceBinding::Moving { asked, .. }) = &mut record.space {
            *asked -= 2 * 60 * 1000;
        }
        true
    })
    .unwrap();
    assert!(joins().is_err(), "an ask is good for two minutes");
    linked::save(&powerhouse.log, &ask).unwrap();
    assert_eq!(joins(), Ok(()));

    let device = lock(&remote.state).saved.grants[0].device.id.clone();
    remote.revoke(&device).unwrap();
    assert!(joins().is_err(), "the pairing it was asked over has ended");
    // Ended a moment later still, in between joining and being tied to that
    // member, it takes the member's own seat with it.
    remote.refuse_member_unless_paired(&key, &window).unwrap();
    assert!(lock(&remote.state).saved.space_phone_revoked.contains(&key));
}

/// Cut short between the list and the link, for longer than an ask is good
/// for: nobody asks again, since the list holds both, so the desk itself
/// makes the link new when it starts or is next dialled.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_cut_short_after_joining_is_made_again() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    paired_on_052(&studio, &powerhouse).await;
    let space = updated(&studio, false, "Studio");
    updated(&powerhouse, true, "Powerhouse");
    studio
        .remote
        .space_bring(&space.id, &[as_a(Server, &powerhouse)])
        .unwrap();
    all_in(&[&studio, &powerhouse]).await;
    let (s, p) = (id(&studio), id(&powerhouse));
    until("they are linked", || knows_on(&powerhouse, &s, "Ada")).await;
    linked::update(&powerhouse.log, &s, |record| {
        record.admission = None;
        record.teammates = Vec::new();
        record.space = Some(linked::SpaceBinding::Moving {
            from: None,
            into: space.id.clone(),
            window: "gone".into(),
            asked: 0,
        });
        true
    })
    .unwrap();
    powerhouse.remote.restore_links();
    until("the link is whole again", || {
        linked::confirmed(&powerhouse.log, &s)
            && knows_on(&powerhouse, &s, "Ada")
            && knows_on(&studio, &p, "Bob")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_that_cannot_join_says_why() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    paired_on_052(&studio, &powerhouse).await;
    let space = updated(&studio, false, "Studio");
    let own = updated(&powerhouse, true, "Powerhouse");
    lock(&powerhouse.remote.state).saved.links_relay_only = true;
    studio
        .remote
        .space_bring(&space.id, &[as_a(Server, &powerhouse)])
        .unwrap();
    until("the reason is shown", || {
        coming(&studio).first().is_some_and(|one| {
            one.state == SpaceComingState::Refused
                && one
                    .problem
                    .as_deref()
                    .is_some_and(|why| why.contains("relay"))
        })
    })
    .await;
    assert_eq!(space_of(&powerhouse), own);
    let list = studio.remote.space_members_served().unwrap();
    assert!(
        list.joining.is_empty(),
        "one that was refused is on no way in"
    );
    lock(&powerhouse.remote.state).saved.links_relay_only = false;
    all_in(&[&studio, &powerhouse]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_channel_that_died_on_the_way_is_picked_up_where_it_stopped() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    paired_on_052(&studio, &powerhouse).await;
    let space = updated(&studio, false, "Studio");
    updated(&powerhouse, true, "Powerhouse");
    let window = window_of(&powerhouse);
    powerhouse
        .remote
        .asked_to_join(asking(&studio), &window, studio.remote.generation())
        .await
        .unwrap();
    // It moved, and the channel ended before anyone signed it in: the desk
    // that asked had got as far as choosing the Space too.
    powerhouse
        .remote
        .move_over(
            &id(&studio),
            &desk_key(&studio),
            &window,
            Some(&space),
            &CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(space_of(&powerhouse), space);
    assert!(members_of(&powerhouse).is_none());
    let record = linked::Record {
        space: Some(linked::SpaceBinding::Chosen {
            id: space.id.clone(),
        }),
        ..link_record(&id(&powerhouse), true, Some(desk_key(&powerhouse)), None)
    };
    linked::save(&studio.log, &record).unwrap();
    studio
        .remote
        .space_bring(&space.id, &[as_a(Server, &powerhouse)])
        .unwrap();
    all_in(&[&studio, &powerhouse]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_an_owners_computer_asks_and_only_a_server_alone_since_its_update_agrees() {
    let studio = desk("ada", "Ada").await;
    let powerhouse = server("bob", "Bob").await;
    paired_on_052(&studio, &powerhouse).await;
    updated(&studio, false, "Studio");
    let own = updated(&powerhouse, true, "Powerhouse");
    // The same key, held by a phone or a companion, over the real seat.
    for (role, kind) in [
        (DeviceRole::Owner, Some(PairKind::Phone)),
        (DeviceRole::Companion, None),
    ] {
        {
            let mut state = lock(&powerhouse.remote.state);
            let device = &mut state.saved.grants[0].device;
            (device.role, device.kind) = (role, kind);
        }
        let mut seat = client::Client::new(studio.store.clone())
            .open(&paired(&studio), None)
            .await
            .unwrap();
        let mut params = serde_json::to_value(asking(&studio)).unwrap();
        params["generation"] = json!(studio.remote.generation());
        let frame = json!({"id": 1, "cmd": "spaces.join", "params": params});
        seat.send(Message::text(frame.to_string())).await.unwrap();
        let reply = answered(&mut seat, 1).await.unwrap();
        assert_eq!(reply["ok"], false, "{reply}");
        // And behind the seat, by the command's own check.
        let key = URL_SAFE_NO_PAD.decode(window_of(&powerhouse)).unwrap();
        let phone = powerhouse.remote.authenticate_v2(&key).unwrap();
        let joins = phone
            .join_space(&asking(&studio), studio.remote.generation())
            .await;
        assert_eq!(
            joins.unwrap_err(),
            "Ask this from a desktop paired with this computer."
        );
        assert_eq!(linked::records(&powerhouse.log), [] as [linked::Record; 0]);
    }
    assert_eq!(space_of(&powerhouse), own);

    // A server installed on this version is not one an update moves, nor is
    // one that chose or shares its Space.
    let window = window_of(&powerhouse);
    let ask = || {
        powerhouse
            .remote
            .asked_to_join(asking(&studio), &window, studio.remote.generation())
    };
    crate::spaces::rename(&powerhouse.log, "Kept").unwrap();
    assert_eq!(ask().await, Ok(Joins::Elsewhere));
    let fresh = server("cleo", "Cleo").await;
    crate::spaces::bootstrap(&fresh.log, true, false, "Fresh").unwrap();
    assert!(!crate::spaces::may_move(&fresh.log, true).unwrap());

    // Out of that Space, by someone at the server, it is free to be asked.
    lock(&powerhouse.remote.state).saved.grants[0].device.role = DeviceRole::Owner;
    crate::spaces::leave(&powerhouse.log, &space_of(&powerhouse).id).unwrap();
    assert_eq!(ask().await, Ok(Joins::Joining));
    studio
        .remote
        .space_bring(&space_of(&studio).id, &[as_a(Server, &powerhouse)])
        .unwrap();
    all_in(&[&studio, &powerhouse]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_chosen_as_a_server_never_comes_in_as_a_desktop() {
    let studio = desk("ada", "Ada").await;
    let mini = desk("bob", "Bob").await;
    paired_on_052(&studio, &mini).await;
    let space = updated(&studio, false, "Studio");
    updated(&mini, false, "Mini");
    studio
        .remote
        .space_bring(&space.id, &[as_a(Server, &mini)])
        .unwrap();
    until("the person is asked about a desktop", || {
        coming(&studio)
            .first()
            .is_some_and(|one| one.state == SpaceComingState::AsDesktop)
    })
    .await;
    assert!(asks(&mini).is_empty(), "and it is not asked meanwhile");
    // One that lies in its hello is refused where it would be signed in.
    crate::spaces::leave(&mini.log, &space_of(&mini).id).unwrap();
    let record = linked::Record {
        space: Some(linked::SpaceBinding::Owner(crate::contract::LinkSpaces {
            local: None,
            peer: Some(space.id.clone()),
        })),
        ..link_record(&id(&studio), false, Some(desk_key(&studio)), None)
    };
    linked::save(&mini.log, &record).unwrap();
    let record = linked::Record {
        space: Some(linked::SpaceBinding::Owner(crate::contract::LinkSpaces {
            local: Some(space.id.clone()),
            peer: None,
        })),
        ..link_record(&id(&mini), true, Some(desk_key(&mini)), None)
    };
    linked::save(&studio.log, &record).unwrap();
    studio.remote.restore_links();
    until("the two are linked, as desks of two lists are", || {
        knows_on(&studio, &id(&mini), "Bob")
    })
    .await;
    assert_eq!(members_of(&studio), keys(&[&studio]));
}

mod phones;
