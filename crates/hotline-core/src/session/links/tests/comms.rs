//! Space-wide cross-desk communications (`links/comms.rs`, Q1): when Space
//! `comms` is off, this desk sends nothing over the link and takes nothing
//! from it; `held_after_restore` overrides `comms`; same-Space cross-desk
//! pairs skip first-contact cards unless escalating (`asks_the_person`).

use super::*;
use crate::contract::{InboxCrossing, InboxItem, InboxState, LinkSide, LinkedFate};
use crate::session::now_ms;
use crate::store::inbox as kept;

const LOU_THERE: &str = "grizzly-desk/lou";
const CLEM_THERE: &str = "laptop-desk/clementine";

#[tokio::test]
async fn no_confirmed_space_hides_even_cached_names_and_refuses_qualified_sends() {
    let (laptop, grizzly) = pair("space-lookup");
    let channel = Channel::open(&laptop, &grizzly);
    let known = record(&laptop, GRIZZLY);
    assert_eq!(known.teammates[0].name, "Lou");
    assert_eq!(list(&laptop, "clementine").await[0]["name"], "Lou");
    for space in [
        None,
        Some(linked::SpaceBinding::invited(&laptop.log).unwrap()),
        Some(linked::SpaceBinding::Bound {
            id: crate::spaces::current(&laptop.log).unwrap().id,
            key: "another-key".into(),
        }),
        Some(linked::SpaceBinding::Bound {
            id: "6bb769f1-9251-4a14-8fb1-77f59b7e75d6".into(),
            key: known.key.clone().unwrap(),
        }),
    ] {
        linked::save(
            &laptop.log,
            &Record {
                space,
                ..known.clone()
            },
        )
        .unwrap();
        assert_eq!(list(&laptop, "clementine").await.len(), 0);
        assert_eq!(laptop.federation_roster_entries(GRIZZLY).len(), 0);
        assert_eq!(laptop.link_side(GRIZZLY), None);
        for address in ["Lou", "Lou on grizzly", LOU_THERE] {
            assert!(send(&laptop, "clementine", address).await.is_err());
        }
    }
    channel.close(&laptop, &grizzly);
    assert_eq!(list(&laptop, "clementine").await.len(), 0);
    assert!(send(&laptop, "clementine", LOU_THERE).await.is_err());
    assert_eq!(sent_there(&laptop).len(), 0);
}

#[tokio::test]
async fn a_legacy_link_neither_sends_nor_closes_waiting_mail_until_unlinked() {
    let (laptop, grizzly) = pair("space-retry");
    Channel::open(&laptop, &grizzly).close(&laptop, &grizzly);
    send(&laptop, "clementine", LOU_THERE).await.unwrap();
    let waiting = sent_there(&laptop);
    assert_eq!(waiting[0].crossing, Some(InboxCrossing::Waiting));
    linked::update(&laptop.log, GRIZZLY, |record| {
        record.space = None;
        true
    })
    .unwrap();
    laptop.forward_to(GRIZZLY);
    laptop.inbox_due(now_ms() + 6 * 86_400_000).await;
    settle().await;
    assert_eq!(sent_there(&laptop), waiting);
    assert!(
        !laptop
            .return_linked("r", LOU_THERE, "done", false, false)
            .await
    );
    laptop.unlinked(GRIZZLY).await.unwrap();
    assert_eq!(sent_there(&laptop)[0].state, InboxState::Closed);
    assert!(linked::record(&laptop.log, GRIZZLY).is_none());
}

/// The channel open both ways, each direction's frames written down.
struct Watched {
    channel: Channel,
    from_laptop: Crossed,
    from_grizzly: Crossed,
}

impl Watched {
    fn open(laptop: &Arc<Room>, grizzly: &Arc<Room>) -> Self {
        let from_laptop = Crossed::default();
        let from_grizzly = Crossed::default();
        let channel = Channel {
            ends: [
                pump_recorded(
                    laptop,
                    grizzly,
                    LAPTOP,
                    GRIZZLY,
                    linked::FEATURES,
                    from_laptop.clone(),
                ),
                pump_recorded(
                    grizzly,
                    laptop,
                    GRIZZLY,
                    LAPTOP,
                    linked::FEATURES,
                    from_grizzly.clone(),
                ),
            ],
        };
        Self {
            channel,
            from_laptop,
            from_grizzly,
        }
    }

    fn laptop_sent(&self) -> Vec<String> {
        std::mem::take(&mut *self.from_laptop.lock().unwrap())
    }

    fn grizzly_sent(&self) -> Vec<String> {
        std::mem::take(&mut *self.from_grizzly.lock().unwrap())
    }
}

async fn send_to(room: &Arc<Room>, from: &str, to: &str, title: &str) -> Result<Value, String> {
    let said = TeammateTools::new(room, from)
        .call(
            "send",
            &json!({"to": [to], "title": title, "message": format!("the words of {title}")}),
        )
        .await?;
    Ok(serde_json::from_str(&said).unwrap_or(Value::String(said)))
}

async fn deliver(room: &Arc<Room>, from_desk: &str, frame: Value) -> Result<Value, String> {
    let delivery: LinkedDelivery =
        serde_json::from_value(frame).map_err(|error| error.to_string())?;
    room.federation_deliver(from_desk, delivery).await
}

fn item_frame(id: &str, from: &str, to: &str) -> Value {
    json!({"kind": "item", "id": id, "fromPersonaId": from, "to": to,
           "title": "Runner 3", "body": "Is runner 3 green?", "wants": "answer"})
}

fn lous(grizzly: &Room) -> Vec<InboxItem> {
    kept::of(&grizzly.log, "lou")
}

fn sent_there(laptop: &Room) -> Vec<InboxItem> {
    kept::of(&laptop.log, LOU_THERE)
}

fn record(room: &Room, desk_id: &str) -> Record {
    linked::record(&room.log, desk_id).unwrap()
}

async fn settle() {
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
}

// ---------------------------------------------------------------------------
// Off sends nothing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn off_sends_nothing_over_any_path_and_on_again_sends_only_what_was_owed() {
    let (laptop, grizzly) = pair("comms-audit");
    laptop.allow_sender("clementine", LOU_THERE).unwrap();
    let watched = Watched::open(&laptop, &grizzly);
    send_to(&grizzly, "lou", "Clementine on laptop", "Owed")
        .await
        .unwrap();
    until("it is in on the laptop", || {
        kept::of(&laptop.log, "clementine").len() == 1
    })
    .await;
    settle().await;
    watched.laptop_sent();
    watched.grizzly_sent();

    set_space_comms(&laptop, false).await;
    until("the laptop said its side is off", || {
        grizzly.links.theirs(LAPTOP) == Some(LinkSide::Off)
    })
    .await;
    assert_eq!(
        laptop.federation_roster_entries(GRIZZLY),
        Vec::<LinkedTeammate>::new()
    );
    assert_eq!(watched.laptop_sent(), ["roster 0 Some(Off)"]);

    let refused = send_to(&laptop, "clementine", "Lou on grizzly", "Not now")
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "Lou is on grizzly. Cross-desk communications with grizzly are off on this desk. Nothing was sent."
    );
    assert_eq!(sent_there(&laptop), Vec::<InboxItem>::new());

    let theirs = kept::of(&laptop.log, "clementine").remove(0);
    TeammateTools::new(&laptop, "clementine")
        .call(
            "update_inbox",
            &json!({"items": [{"id": theirs.id, "state": "closed", "outcome": "noted"}]}),
        )
        .await
        .unwrap();
    for _ in 0..3 {
        laptop.forward_to(GRIZZLY);
        laptop.inbox_due(now_ms()).await;
        settle().await;
    }
    assert_eq!(watched.laptop_sent(), Vec::<String>::new());
    assert_eq!(
        kept::of(&laptop.log, "clementine")[0].far_told,
        Some(LinkedFate::In),
        "the receipt is still owed"
    );
    let watched = {
        watched.channel.close(&laptop, &grizzly);
        Watched::open(&laptop, &grizzly)
    };
    settle().await;
    assert_eq!(watched.laptop_sent(), ["roster 0 Some(Off)"]);

    set_space_comms(&laptop, true).await;
    until("the receipt went", || {
        kept::of(&laptop.log, "clementine")[0].far_told == Some(LinkedFate::Closed)
    })
    .await;
    let sent = watched.laptop_sent();
    assert!(sent.contains(&"deliver receipt".to_string()), "{sent:?}");
    assert!(
        sent.iter()
            .all(|frame| frame == "deliver receipt" || frame.starts_with("roster ")),
        "{sent:?}"
    );
    assert!(sent.contains(&"roster 1 Some(On)".to_string()), "{sent:?}");
}

#[tokio::test]
async fn the_one_door_out_sends_no_kind_of_delivery_while_either_side_is_off() {
    let (laptop, grizzly) = pair("comms-door-out");
    let watched = Watched::open(&laptop, &grizzly);
    settle().await;
    watched.laptop_sent();
    let kinds: Vec<LinkedDelivery> = [
        item_frame("i1", "clementine", "lou"),
        json!({"kind": "receipt", "id": "i1", "fate": "in"}),
        json!({"kind": "fetch", "id": "i1", "file": 0, "at": 0, "len": 10}),
        json!({"kind": "result", "requestId": "r", "reply": "done", "failed": false}),
    ]
    .into_iter()
    .map(|frame| serde_json::from_value(frame).unwrap())
    .collect();
    for off_here in [true, false] {
        if off_here {
            set_space_comms(&laptop, false).await;
        } else {
            set_space_comms(&laptop, true).await;
            set_space_comms(&grizzly, false).await;
            until("the laptop heard grizzly is off", || {
                laptop.links.theirs(GRIZZLY) == Some(LinkSide::Off)
            })
            .await;
        }
        for kind in &kinds {
            assert_eq!(
                laptop.deliver_over(GRIZZLY, kind).await,
                Err(CallError::Off),
                "{kind:?}"
            );
        }
        settle().await;
        let sent = watched.laptop_sent();
        assert!(
            sent.iter().all(|frame| frame.starts_with("roster ")),
            "off here: {off_here}: {sent:?}"
        );
    }
}

#[tokio::test]
async fn a_result_owed_waits_while_off_as_for_a_link_down() {
    let (laptop, grizzly) = pair("comms-result");
    let _watched = Watched::open(&laptop, &grizzly);
    settle().await;
    set_space_comms(&grizzly, false).await;
    assert!(
        !grizzly
            .return_linked("r1", CLEM_THERE, "done", false, false)
            .await,
        "it waits"
    );
    set_space_comms(&grizzly, true).await;
    until("the laptop heard grizzly is on", || {
        laptop.links.theirs(GRIZZLY) == Some(LinkSide::On)
    })
    .await;
    assert!(
        grizzly
            .return_linked("r1", CLEM_THERE, "done", false, false)
            .await,
        "on again it goes"
    );
}

// ---------------------------------------------------------------------------
// Off takes nothing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn off_refuses_every_delivery_and_reads_no_teammate_from_the_roster() {
    let (laptop, grizzly) = pair("comms-in");
    let watched = Watched::open(&laptop, &grizzly);
    settle().await;
    linked::update(&laptop.log, GRIZZLY, |record| {
        record.teammates = vec![linked::Known {
            persona_id: "lou".into(),
            name: "Lou".into(),
        }];
        true
    })
    .unwrap();
    set_space_comms(&laptop, false).await;
    let answer = deliver(&laptop, GRIZZLY, item_frame("i1", "lou", "clementine"))
        .await
        .unwrap();
    assert_eq!(
        (answer["delivery"].as_str(), answer["why"].as_str()),
        (Some("refused"), Some("paused"))
    );
    for frame in [
        json!({"kind": "receipt", "id": "i1", "fate": "in"}),
        json!({"kind": "fetch", "id": "i1", "file": 0, "at": 0, "len": 10}),
        json!({"kind": "result", "requestId": "r", "reply": "done", "failed": false}),
        json!({"kind": "request", "requestId": "r", "fromPersonaId": "lou", "to": "clementine",
               "message": "m", "intent": "ask"}),
        json!({"kind": "aside", "id": "a", "fromPersonaId": "lou", "to": "clementine",
               "from": {"kind": "side", "key": "s1"}, "text": "t", "level": "note"}),
    ] {
        assert_eq!(
            deliver(&laptop, GRIZZLY, frame.clone()).await,
            Err(linked::COMMS_OFF.to_string()),
            "{frame}"
        );
    }
    assert_eq!(kept::of(&laptop.log, "clementine"), Vec::<InboxItem>::new());

    laptop
        .federation_roster(
            GRIZZLY,
            vec![LinkedTeammate {
                persona_id: "mal".into(),
                name: "Mal".into(),
                state: "idle".into(),
                ..Default::default()
            }],
            linked::FEATURES.iter().map(ToString::to_string).collect(),
            Some(LinkSide::On),
        )
        .unwrap();
    assert_eq!(laptop.links.roster(GRIZZLY), Some(Vec::new()));
    assert_eq!(
        record(&laptop, GRIZZLY).teammates.len(),
        1,
        "names not written"
    );
    let listed = list(&laptop, "clementine").await;
    let lou = listed
        .iter()
        .find(|row| row["personaId"] == "grizzly-desk/lou")
        .unwrap();
    assert_eq!(lou["state"], "off");
    assert_eq!(
        lou["activity"],
        "Cross-desk communications with grizzly are off on this desk."
    );
    assert!(!listed.iter().any(|row| row["name"] == "Mal"), "{listed:?}");
    let refused = send(&laptop, "clementine", "Lou on grizzly")
        .await
        .unwrap_err();
    assert!(refused.contains("are off on this desk"), "{refused}");
    drop(watched);
}

#[tokio::test]
async fn their_side_off_refuses_a_send_in_words_that_say_whose_switch_it_is() {
    let (laptop, grizzly) = pair("comms-theirs");
    let _watched = Watched::open(&laptop, &grizzly);
    settle().await;
    set_space_comms(&grizzly, false).await;
    until("the laptop heard", || {
        laptop.links.theirs(GRIZZLY) == Some(LinkSide::Off)
    })
    .await;
    let refused = send_to(&laptop, "clementine", "Lou on grizzly", "Now")
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "Lou is on grizzly. grizzly has cross-desk communications with this desk turned off. Nothing was sent."
    );
    let listed = list(&laptop, "clementine").await;
    let lou = listed
        .iter()
        .find(|row| row["personaId"] == "grizzly-desk/lou")
        .unwrap();
    assert_eq!(lou["state"], "off");
    assert_eq!(
        laptop.federation_roster_entries(GRIZZLY),
        Vec::<LinkedTeammate>::new()
    );
}

// ---------------------------------------------------------------------------
// In flight
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_item_waiting_to_go_closes_when_either_side_turns_off_and_never_goes_after() {
    let (laptop, grizzly) = pair("comms-waiting");
    let watched = Watched::open(&laptop, &grizzly);
    settle().await;
    watched.channel.close(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "Waiting")
        .await
        .unwrap();
    assert_eq!(
        sent_there(&laptop)[0].crossing,
        Some(InboxCrossing::Waiting)
    );
    set_space_comms(&laptop, false).await;
    let closed = sent_there(&laptop).remove(0);
    assert_eq!(closed.state, InboxState::Closed);
    assert_eq!(
        closed.reason.as_deref(),
        Some(
            "Cross-desk communications with grizzly were turned off on this desk before grizzly said it arrived."
        )
    );
    set_space_comms(&laptop, true).await;
    let watched = Watched::open(&laptop, &grizzly);
    settle().await;
    assert!(lous(&grizzly).is_empty(), "nothing fires on again");
    assert!(
        !watched
            .laptop_sent()
            .iter()
            .any(|frame| frame == "deliver item")
    );

    watched.channel.close(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "Waiting too")
        .await
        .unwrap();
    set_space_comms(&grizzly, false).await;
    let _watched = Watched::open(&laptop, &grizzly);
    until("it closed as the laptop heard", || {
        sent_there(&laptop)
            .iter()
            .any(|item| item.title == "Waiting too" && item.state == InboxState::Closed)
    })
    .await;
    let closed = sent_there(&laptop)
        .into_iter()
        .find(|item| item.title == "Waiting too")
        .unwrap();
    assert_eq!(
        closed.reason.as_deref(),
        Some(
            "grizzly turned cross-desk communications with this desk off before it said it arrived."
        )
    );
    assert_eq!(lous(&grizzly), Vec::<InboxItem>::new());
}

#[tokio::test]
async fn a_held_item_is_kept_through_off_and_its_card_comes_back_on() {
    let (laptop, grizzly) = pair("comms-held");
    let _watched = Watched::open(&laptop, &grizzly);
    settle().await;
    send_to(&laptop, "clementine", "Lou on grizzly", "Held")
        .await
        .unwrap();
    until("held on grizzly", || {
        lous(&grizzly).first().is_some_and(|item| item.held)
    })
    .await;
    let cards = |room: &Room| {
        room.tape("lou")
            .into_iter()
            .filter(|event| {
                event["kind"] == "permission" && event.get("decision").is_none_or(Value::is_null)
            })
            .count()
    };
    until("its card", || cards(&grizzly) == 1).await;
    set_space_comms(&grizzly, false).await;
    until("its card is down", || cards(&grizzly) == 0).await;
    assert!(lous(&grizzly)[0].held && lous(&grizzly)[0].state != InboxState::Closed);
    set_space_comms(&grizzly, true).await;
    until("its card is back", || cards(&grizzly) == 1).await;
}

#[tokio::test]
async fn held_after_a_restore_wins_over_the_switch_and_the_switch_applies_once_let_go() {
    let (laptop, grizzly) = pair("comms-held-wins");
    let _watched = Watched::open(&laptop, &grizzly);
    settle().await;
    set_space_comms(&laptop, false).await;
    crate::backup::hold(laptop.log.root(), "theirs.hotlinebackup").unwrap();
    assert_eq!(laptop.link_side(GRIZZLY), None);
    assert_eq!(
        laptop.federation_roster_entries(GRIZZLY),
        Vec::<LinkedTeammate>::new()
    );
    let answer = deliver(&laptop, GRIZZLY, item_frame("h1", "lou", "clementine"))
        .await
        .unwrap();
    assert_eq!(answer["delivery"], "later");
    let receipt = json!({"kind": "receipt", "id": "x", "fate": "in"});
    let refused = deliver(&laptop, GRIZZLY, receipt.clone())
        .await
        .unwrap_err();
    assert!(refused.contains("restored a backup"), "{refused}");

    laptop.let_them_work().await.unwrap();
    assert_eq!(laptop.link_side(GRIZZLY), Some(LinkSide::Off));
    let answer = deliver(&laptop, GRIZZLY, item_frame("h2", "lou", "clementine"))
        .await
        .unwrap();
    assert_eq!(answer["why"], "paused");
    assert_eq!(
        deliver(&laptop, GRIZZLY, receipt).await,
        Err(linked::COMMS_OFF.to_string())
    );
}

#[tokio::test]
async fn off_answers_paused_before_looking_at_the_receiver_or_an_item_sent_before() {
    let (laptop, grizzly) = pair("comms-door-first");
    let _watched = Watched::open(&laptop, &grizzly);
    settle().await;
    let first = deliver(&laptop, GRIZZLY, item_frame("d1", "lou", "clementine"))
        .await
        .unwrap();
    assert_ne!(first["why"], "paused");
    set_space_comms(&laptop, false).await;
    for frame in [
        item_frame("d1", "lou", "clementine"),
        item_frame("d2", "lou", "nobody-here"),
        item_frame("d3", "lou", "clementine"),
    ] {
        let answer = deliver(&laptop, GRIZZLY, frame.clone()).await.unwrap();
        assert_eq!(
            (answer["delivery"].as_str(), answer["why"].as_str()),
            (Some("refused"), Some("paused")),
            "{frame}"
        );
    }
}

/// Q1: same-Space cross-desk pairs skip the first-contact card when access
/// does not escalate (`asks_the_person == false`), and still raise a card
/// when the target has wider access (`asks_the_person == true`).
#[tokio::test]
async fn same_space_skips_first_contact_card_unless_escalating() {
    let (laptop, grizzly) = pair("comms-same-space");
    let laptop_key = URL_SAFE_NO_PAD.encode([3u8; 32]);
    let grizzly_key = URL_SAFE_NO_PAD.encode([4u8; 32]);
    let space_id = crate::spaces::current(&grizzly.log).unwrap().id;
    linked::update(&grizzly.log, LAPTOP, |record| {
        record.key = Some(laptop_key.clone());
        record.space = Some(linked::SpaceBinding::Bound {
            id: space_id.clone(),
            key: laptop_key.clone(),
        });
        true
    })
    .unwrap();
    linked::update(&laptop.log, GRIZZLY, |record| {
        record.key = Some(grizzly_key.clone());
        record.space = Some(linked::SpaceBinding::Bound {
            id: space_id,
            key: grizzly_key.clone(),
        });
        true
    })
    .unwrap();
    admit_in_space(&grizzly, LAPTOP, &laptop_key);
    admit_in_space(&laptop, GRIZZLY, &grizzly_key);
    assert!(grizzly.in_same_space(LAPTOP));
    assert!(laptop.in_same_space(GRIZZLY));

    let caller = persona("laptop-desk/clementine");
    let mut same_access = persona("lou");
    same_access.node = None;
    same_access.reach = Some(crate::contract::Reach::Workspace);
    let mut same_caller = caller;
    same_caller.node = Some(crate::contract::PersonaNode {
        id: LAPTOP.into(),
        name: "laptop".into(),
    });
    same_caller.reach = Some(crate::contract::Reach::Workspace);
    same_caller.backend_id = same_access.backend_id.clone();
    assert!(
        grizzly.collaboration_granted(&same_caller, &same_access),
        "same-Space non-escalating pair skips first-contact card"
    );

    let mut wider_target = same_access;
    wider_target.reach = Some(crate::contract::Reach::Machine);
    assert!(
        !grizzly.collaboration_granted(&same_caller, &wider_target),
        "same-Space escalating pair still requires a card"
    );
}
