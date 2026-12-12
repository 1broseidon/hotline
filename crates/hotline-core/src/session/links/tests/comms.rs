//! "Allow cross-desk communications" (`links/comms.rs`): a side that is off
//! sends nothing over the link and takes nothing from it, the one ask that
//! crosses an off side is bounded, and what was in flight is settled plainly
//! (`docs/design/agent-inbox.md`, Across a link, The switch).

use super::*;
use crate::contract::{CommsAnswer, InboxCrossing, InboxItem, InboxState, LinkSide, LinkedFate};
use crate::store::inbox as kept;

const LOU_THERE: &str = "grizzly-desk/lou";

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
        assert!(laptop.federation_ask_comms(GRIZZLY).is_err());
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
    // The old switch could be off at upgrade. That must not close the
    // queue as if the person had just turned it off.
    linked::update(&laptop.log, GRIZZLY, |record| {
        record.space = None;
        record.paused = true;
        true
    })
    .unwrap();
    assert!(laptop.take_messages(GRIZZLY, true, false).await.is_err());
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
const CLEM_THERE: &str = "laptop-desk/clementine";

/// The channel open both ways, each direction's frames written down.
struct Watched {
    channel: Channel,
    /// What the laptop sent grizzly.
    from_laptop: Crossed,
    /// What grizzly sent the laptop.
    from_grizzly: Crossed,
}

impl Watched {
    fn open(laptop: &Arc<Room>, grizzly: &Arc<Room>) -> Self {
        Self::open_saying(laptop, grizzly, linked::FEATURES)
    }

    /// Grizzly's roster saying it takes `grizzlys`: an older desk says less.
    fn open_saying(laptop: &Arc<Room>, grizzly: &Arc<Room>, grizzlys: &[&str]) -> Self {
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
                    grizzlys,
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

    /// What the laptop sent grizzly since this was last asked.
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

fn side_of(answer: &Value) -> Option<LinkSide> {
    serde_json::from_value::<CommsAnswer>(answer.clone())
        .unwrap()
        .side
}

/// Lets the pumps and the passes they start settle.
async fn settle() {
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
}

// ---------------------------------------------------------------------------
// Off sends nothing
// ---------------------------------------------------------------------------

/// The outbound audit (`docs/security.md`, Allow cross-desk communications):
/// with the laptop's side off, it publishes nobody to grizzly, a teammate's
/// `send` there is refused in plain words and keeps nothing, an item waiting
/// to go closes, saying so, a receipt it owes waits, and nothing else is
/// sent however often its passes run, its clock ticks or the channel opens
/// again. On again, what it owed goes, and nothing it closed does.
#[tokio::test]
async fn off_sends_nothing_over_any_path_and_on_again_sends_only_what_was_owed() {
    let (laptop, grizzly) = pair("comms-audit");
    laptop.allow_sender("clementine", LOU_THERE).unwrap();
    let watched = Watched::open(&laptop, &grizzly);
    // An item from Lou in Clementine's inbox, which the laptop will owe a
    // receipt for once Clementine closes it.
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

    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    until("the laptop said its side is off", || {
        grizzly.links.theirs(LAPTOP) == Some(LinkSide::Off)
    })
    .await;
    // Roster: nobody, and the side.
    assert_eq!(
        laptop.federation_roster_entries(GRIZZLY),
        Vec::<LinkedTeammate>::new()
    );
    assert_eq!(watched.laptop_sent(), ["roster 0 Some(Off)"]);

    // Items: a send is refused before anything is kept.
    let refused = send_to(&laptop, "clementine", "Lou on grizzly", "Not now")
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "Lou is on grizzly. Cross-desk communications with grizzly are off on this desk. Nothing was sent."
    );
    assert_eq!(sent_there(&laptop), Vec::<InboxItem>::new());

    // Receipts: Clementine closes Lou's item; the receipt is owed, not sent.
    let theirs = kept::of(&laptop.log, "clementine").remove(0);
    TeammateTools::new(&laptop, "clementine")
        .call(
            "update_inbox",
            &json!({"items": [{"id": theirs.id, "state": "closed", "outcome": "noted"}]}),
        )
        .await
        .unwrap();
    // Passes, the clock and a channel opened again all send nothing.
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

    // On again: the owed receipt goes, and the roster names Clementine.
    laptop.take_messages(GRIZZLY, true, true).await.unwrap();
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

/// Every delivery this desk sends goes through one door, which sends none
/// while either side is off: an item, a receipt, a piece of a file, a
/// result. Here each kind is offered to it while the laptop's side is off,
/// and while grizzly's is, and none crosses.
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
            laptop.take_messages(GRIZZLY, false, false).await.unwrap();
        } else {
            laptop.take_messages(GRIZZLY, true, true).await.unwrap();
            grizzly.take_messages(LAPTOP, false, false).await.unwrap();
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

/// A result of a request from before the inbox waits, saved, while either
/// side is off, as it does while the link is down: never sent, never lost.
#[tokio::test]
async fn a_result_owed_waits_while_off_as_for_a_link_down() {
    let (laptop, grizzly) = pair("comms-result");
    let _watched = Watched::open(&laptop, &grizzly);
    settle().await;
    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
    assert!(
        !grizzly
            .return_linked("r1", CLEM_THERE, "done", false, false)
            .await,
        "it waits"
    );
    grizzly.take_messages(LAPTOP, true, true).await.unwrap();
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

/// With the laptop's side off, every delivery grizzly sends is refused at
/// the door: an item with its `paused` code (what an older desk reads), the
/// rest with the words that mean off. Grizzly's teammates are not read from
/// its roster: Lou is listed as last heard of, `off`, with why, and offered
/// to nobody.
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
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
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

    // A roster from grizzly naming a newcomer is read for its side alone.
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
    // Lou on grizzly, named, is refused in the same words.
    let refused = send(&laptop, "clementine", "Lou on grizzly")
        .await
        .unwrap_err();
    assert!(refused.contains("are off on this desk"), "{refused}");
    drop(watched);
}

/// Grizzly's side off, as its roster says: the laptop, whose side is on,
/// offers grizzly's teammates to nobody and refuses a send there in words
/// that say whose switch it is.
#[tokio::test]
async fn their_side_off_refuses_a_send_in_words_that_say_whose_switch_it_is() {
    let (laptop, grizzly) = pair("comms-theirs");
    let _watched = Watched::open(&laptop, &grizzly);
    settle().await;
    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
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

/// An item waiting to go (the channel down) when this side is turned off
/// closes then, saying so, and is never sent: on again with the channel up,
/// grizzly gets nothing. One waiting when the other side turns off closes as
/// this desk hears it, in that side's words.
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
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    let closed = sent_there(&laptop).remove(0);
    assert_eq!(closed.state, InboxState::Closed);
    assert_eq!(
        closed.reason.as_deref(),
        Some(
            "Cross-desk communications with grizzly were turned off on this desk before grizzly said it arrived."
        )
    );
    laptop.take_messages(GRIZZLY, true, true).await.unwrap();
    let watched = Watched::open(&laptop, &grizzly);
    settle().await;
    assert!(lous(&grizzly).is_empty(), "nothing fires on again");
    assert!(
        !watched
            .laptop_sent()
            .iter()
            .any(|frame| frame == "deliver item")
    );

    // Grizzly turns its side off while the laptop's next item waits.
    watched.channel.close(&laptop, &grizzly);
    send_to(&laptop, "clementine", "Lou on grizzly", "Waiting too")
        .await
        .unwrap();
    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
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

/// What already crossed stays where it is: an item held on grizzly for its
/// person's card when grizzly turns off has its card taken down and is kept;
/// on again, its card is back. Nothing is lost that was held.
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
    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
    until("its card is down", || cards(&grizzly) == 0).await;
    assert!(lous(&grizzly)[0].held && lous(&grizzly)[0].state != InboxState::Closed);
    grizzly.take_messages(LAPTOP, true, true).await.unwrap();
    until("its card is back", || cards(&grizzly) == 1).await;
}

// ---------------------------------------------------------------------------
// The ask
// ---------------------------------------------------------------------------

/// Grizzly's side off; the laptop's person turns the laptop's on. The laptop
/// asks, grizzly raises one card, the laptop shows it waiting; Allow there
/// turns grizzly's side on and the two desks talk again, end to end.
#[tokio::test]
async fn turning_on_asks_the_other_desk_and_allow_there_brings_both_sides_on() {
    let (laptop, grizzly) = pair("comms-allow");
    let watched = Watched::open(&laptop, &grizzly);
    settle().await;
    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    settle().await;
    watched.laptop_sent();
    laptop.take_messages(GRIZZLY, true, false).await.unwrap();
    until("grizzly's card is up", || {
        record(&grizzly, LAPTOP).asked_at.is_some()
    })
    .await;
    until("the laptop heard it waits", || {
        laptop.links.theirs(GRIZZLY) == Some(LinkSide::Asked)
    })
    .await;
    assert!(!record(&laptop, GRIZZLY).asking, "asked, and answered");
    let sent = watched.laptop_sent();
    assert_eq!(
        sent.iter().filter(|frame| *frame == "ask_comms").count(),
        1,
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .all(|frame| frame == "ask_comms" || frame.starts_with("roster 0 ")),
        "nothing else goes to a desk whose side is off: {sent:?}"
    );
    // The card is the desk's own notice: no teammate's tape has it.
    assert!(
        !grizzly
            .tape("lou")
            .iter()
            .any(|event| event.to_string().contains("cross-desk")),
        "no teammate hears of it"
    );

    grizzly.answer_comms(LAPTOP, true).await.unwrap();
    assert!(!record(&grizzly, LAPTOP).paused);
    assert_eq!(record(&grizzly, LAPTOP).asked_at, None);
    until("the laptop heard grizzly is on", || {
        laptop.links.theirs(GRIZZLY) == Some(LinkSide::On)
    })
    .await;
    until("the laptop knows Lou again", || {
        laptop
            .links
            .roster(GRIZZLY)
            .is_some_and(|roster| roster.iter().any(|row| row.persona_id == "lou"))
    })
    .await;
    send_to(&laptop, "clementine", "Lou on grizzly", "Back")
        .await
        .unwrap();
    until("it reached grizzly", || lous(&grizzly).len() == 1).await;
}

/// One open ask per link, however often it is asked; a no is answered with
/// the no for a day and raises no card, and after the day a card may come
/// again; an ask from a desk whose own side is not on raises none; and the
/// answer is only ever to an ask still open.
#[tokio::test]
async fn one_open_ask_per_link_a_no_holds_for_a_day_and_only_an_on_side_may_ask() {
    let (laptop, grizzly) = pair("comms-bounds");
    let _watched = Watched::open(&laptop, &grizzly);
    settle().await;
    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
    assert_eq!(
        grizzly.answer_comms(LAPTOP, true).await.unwrap_err(),
        "laptop is not asking now."
    );

    // The laptop's side is on (its roster said so): the first ask raises the
    // card, and a hundred more change nothing.
    until("the laptop heard grizzly is off", || {
        laptop.links.theirs(GRIZZLY) == Some(LinkSide::Off)
    })
    .await;
    assert_eq!(grizzly.links.theirs(LAPTOP), Some(LinkSide::On));
    assert_eq!(
        side_of(&grizzly.federation_ask_comms(LAPTOP).unwrap()),
        Some(LinkSide::Asked)
    );
    let raised = record(&grizzly, LAPTOP).asked_at;
    let writes = grizzly.log.load(&StreamId::Room).len();
    for _ in 0..100 {
        assert_eq!(
            side_of(&grizzly.federation_ask_comms(LAPTOP).unwrap()),
            Some(LinkSide::Asked)
        );
    }
    assert_eq!(record(&grizzly, LAPTOP).asked_at, raised);
    assert_eq!(
        grizzly.log.load(&StreamId::Room).len(),
        writes,
        "an ask already open writes nothing"
    );

    // No: the card goes, and asks within the day are answered with the no.
    grizzly.answer_comms(LAPTOP, false).await.unwrap();
    let after_no = record(&grizzly, LAPTOP);
    assert!(after_no.paused && after_no.asked_at.is_none() && after_no.declined_at.is_some());
    for _ in 0..10 {
        assert_eq!(
            side_of(&grizzly.federation_ask_comms(LAPTOP).unwrap()),
            Some(LinkSide::Declined)
        );
    }
    assert_eq!(record(&grizzly, LAPTOP).asked_at, None, "no card");
    assert_eq!(
        grizzly.answer_comms(LAPTOP, true).await.unwrap_err(),
        "laptop is not asking now.",
        "an answer to the card it had is refused"
    );
    // A day on, it may ask once more.
    linked::update(&grizzly.log, LAPTOP, |record| {
        record.declined_at = Some(now_ms() - linked::ASK_AGAIN_AFTER_MS - 1);
        true
    })
    .unwrap();
    assert_eq!(
        side_of(&grizzly.federation_ask_comms(LAPTOP).unwrap()),
        Some(LinkSide::Asked)
    );
    grizzly.answer_comms(LAPTOP, false).await.unwrap();

    // A desk whose own side is off may not ask: no card.
    linked::update(&grizzly.log, LAPTOP, |record| {
        record.declined_at = None;
        true
    })
    .unwrap();
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    until("grizzly heard the laptop is off", || {
        grizzly.links.theirs(LAPTOP) == Some(LinkSide::Off)
    })
    .await;
    assert_eq!(
        side_of(&grizzly.federation_ask_comms(LAPTOP).unwrap()),
        Some(LinkSide::Off)
    );
    assert_eq!(record(&grizzly, LAPTOP).asked_at, None);

    // A desk not linked is not heard at all; one whose side is on is told so.
    assert!(grizzly.federation_ask_comms("mallory-desk").is_err());
    grizzly.take_messages(LAPTOP, true, true).await.unwrap();
    assert_eq!(
        side_of(&grizzly.federation_ask_comms(LAPTOP).unwrap()),
        Some(LinkSide::On)
    );
}

/// Turning a side off asks nobody, and turning it on when the other side is
/// on already, or quietly (the window that sets both), asks nobody either.
#[tokio::test]
async fn off_asks_nobody_and_on_asks_only_when_the_other_side_is_not_on() {
    let (laptop, grizzly) = pair("comms-quiet");
    let watched = Watched::open(&laptop, &grizzly);
    settle().await;
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    laptop.take_messages(GRIZZLY, true, false).await.unwrap();
    settle().await;
    assert!(
        !watched
            .laptop_sent()
            .iter()
            .any(|frame| frame == "ask_comms")
    );
    assert!(!record(&laptop, GRIZZLY).asking);

    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
    laptop.take_messages(GRIZZLY, false, true).await.unwrap();
    laptop.take_messages(GRIZZLY, true, true).await.unwrap();
    settle().await;
    assert!(
        !watched
            .laptop_sent()
            .iter()
            .any(|frame| frame == "ask_comms")
    );
    assert_eq!(record(&grizzly, LAPTOP).asked_at, None);
}

/// An older desk (its roster says no `comms`) is never asked and its silence
/// shuts nothing: with the laptop's side on, items go as before; with it off,
/// the laptop sends it nothing and its items meet the `paused` code it reads.
#[tokio::test]
async fn an_older_desk_is_never_asked_and_off_still_holds_on_this_side() {
    let (laptop, grizzly) = pair("comms-older");
    let watched = Watched::open_saying(&laptop, &grizzly, &["asides", linked::INBOX]);
    settle().await;
    assert_eq!(laptop.links.theirs(GRIZZLY), None);
    // Even a side the older desk's roster named is not read without the word.
    laptop
        .federation_roster(
            GRIZZLY,
            Vec::new(),
            vec!["asides".into(), linked::INBOX.into()],
            Some(LinkSide::Off),
        )
        .unwrap();
    assert_eq!(laptop.links.theirs(GRIZZLY), None);
    grizzly
        .federation_roster(LAPTOP, Vec::new(), Vec::new(), None)
        .ok();
    watched.channel.close(&laptop, &grizzly);
    let watched = Watched::open_saying(&laptop, &grizzly, &["asides", linked::INBOX]);
    settle().await;
    send_to(&laptop, "clementine", "Lou on grizzly", "Before")
        .await
        .unwrap();
    until("it reached the older desk", || lous(&grizzly).len() == 1).await;

    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    laptop.take_messages(GRIZZLY, true, false).await.unwrap();
    settle().await;
    assert!(!record(&laptop, GRIZZLY).asking, "never asked");
    assert!(
        !watched
            .laptop_sent()
            .iter()
            .any(|frame| frame == "ask_comms")
    );

    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    settle().await;
    watched.laptop_sent();
    let answer = deliver(&laptop, GRIZZLY, item_frame("o1", "lou", "clementine"))
        .await
        .unwrap();
    assert_eq!(answer["why"], "paused");
    laptop.forward_to(GRIZZLY);
    settle().await;
    assert!(
        watched
            .laptop_sent()
            .iter()
            .all(|frame| frame.starts_with("roster 0 ")),
        "nothing goes to it while off"
    );
}

// ---------------------------------------------------------------------------
// Held wins
// ---------------------------------------------------------------------------

/// A desk held after a restore says no side, takes an item as `later`,
/// refuses the rest as held, and answers an ask "not now" with no card,
/// whatever its switch says; let go, its switch applies, off included.
#[tokio::test]
async fn held_after_a_restore_wins_over_the_switch_and_the_switch_applies_once_let_go() {
    let (laptop, grizzly) = pair("comms-held-wins");
    let _watched = Watched::open(&laptop, &grizzly);
    settle().await;
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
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
    assert_eq!(
        side_of(&laptop.federation_ask_comms(GRIZZLY).unwrap()),
        None
    );
    assert_eq!(record(&laptop, GRIZZLY).asked_at, None);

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

/// A no from the other desk turns the asking desk's own side back off, so
/// its switch says what is true (nothing was crossing either way). The
/// person here can always turn their own side on again: within that desk's
/// day it is on and not live, and nothing is asked, as that desk would only
/// answer with the no. A no heard before that desk went away blocks nothing.
#[tokio::test]
async fn a_no_turns_the_asking_side_off_and_the_person_may_turn_it_on_again_asking_nothing() {
    let (laptop, grizzly) = pair("comms-declined");
    let watched = Watched::open(&laptop, &grizzly);
    settle().await;
    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    until("the laptop heard grizzly is off", || {
        laptop.links.theirs(GRIZZLY) == Some(LinkSide::Off)
    })
    .await;
    laptop.take_messages(GRIZZLY, true, false).await.unwrap();
    until("grizzly's card is up", || {
        record(&grizzly, LAPTOP).asked_at.is_some()
    })
    .await;
    until("the laptop heard the ask is up", || {
        laptop.links.theirs(GRIZZLY) == Some(LinkSide::Asked)
    })
    .await;
    grizzly.answer_comms(LAPTOP, false).await.unwrap();
    until("the laptop's side went back off", || {
        record(&laptop, GRIZZLY).paused
    })
    .await;
    assert_eq!(laptop.links.theirs(GRIZZLY), Some(LinkSide::Declined));
    assert!(!record(&laptop, GRIZZLY).asking);
    settle().await;
    watched.laptop_sent();

    // On again by the person: on, its ask waiting out that desk's day
    // unsent, and it stays on.
    laptop.take_messages(GRIZZLY, true, false).await.unwrap();
    settle().await;
    let on_again = record(&laptop, GRIZZLY);
    assert!(!on_again.paused && on_again.asking, "{on_again:?}");
    assert!(
        !watched
            .laptop_sent()
            .iter()
            .any(|frame| frame == "ask_comms"),
        "nothing was asked"
    );
    laptop.forward_to(GRIZZLY);
    settle().await;
    assert!(
        !record(&laptop, GRIZZLY).paused,
        "a no already standing turns nothing off"
    );
    assert_eq!(
        laptop.comms_shut(GRIZZLY),
        Some(crate::session::links::Shut::There)
    );

    // A no heard before grizzly went away blocks nothing either.
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    watched.channel.close(&laptop, &grizzly);
    assert_eq!(laptop.links.theirs(GRIZZLY), Some(LinkSide::Declined));
    laptop.take_messages(GRIZZLY, true, false).await.unwrap();
    assert!(!record(&laptop, GRIZZLY).paused);
}

/// Nothing a linked desk sends turns this side on: not a roster saying any
/// side, not an ask, not any delivery, not a no or a yes of its own.
#[tokio::test]
async fn nothing_a_linked_desk_sends_turns_this_side_on() {
    let (laptop, grizzly) = pair("comms-never-on");
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    let features: Vec<String> = linked::FEATURES.iter().map(ToString::to_string).collect();
    for side in [
        Some(LinkSide::On),
        Some(LinkSide::Asked),
        Some(LinkSide::Declined),
        Some(LinkSide::Off),
        None,
    ] {
        laptop
            .federation_roster(GRIZZLY, Vec::new(), features.clone(), side)
            .unwrap();
        let _ = laptop.federation_ask_comms(GRIZZLY);
        for frame in [
            item_frame("n1", "lou", "clementine"),
            json!({"kind": "receipt", "id": "n1", "fate": "in"}),
            json!({"kind": "fetch", "id": "n1", "file": 0, "at": 0, "len": 1}),
            json!({"kind": "result", "requestId": "r", "reply": "on", "failed": false}),
        ] {
            let _ = deliver(&laptop, GRIZZLY, frame).await;
        }
        settle().await;
        assert!(record(&laptop, GRIZZLY).paused, "{side:?}");
    }
    // Its ask raised a card, which only the person here answers.
    assert!(record(&laptop, GRIZZLY).asked_at.is_some());
    drop(grizzly);
}

/// This side off answers a linked desk's item `paused` before anything here
/// is looked at: a receiver that is gone and an item it sent before read
/// the same as any other.
#[tokio::test]
async fn off_answers_paused_before_looking_at_the_receiver_or_an_item_sent_before() {
    let (laptop, grizzly) = pair("comms-door-first");
    let _watched = Watched::open(&laptop, &grizzly);
    settle().await;
    let first = deliver(&laptop, GRIZZLY, item_frame("d1", "lou", "clementine"))
        .await
        .unwrap();
    assert_ne!(first["why"], "paused");
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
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

/// Turning this side on by hand while the other desk's ask is open is the
/// card's Allow: the ask is settled, and nothing is asked back, since that
/// side is on already.
#[tokio::test]
async fn turning_on_by_hand_while_asked_is_allow_and_asks_nothing_back() {
    let (laptop, grizzly) = pair("comms-by-hand");
    let watched = Watched::open(&laptop, &grizzly);
    settle().await;
    grizzly.take_messages(LAPTOP, false, false).await.unwrap();
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    until("the laptop heard grizzly is off", || {
        laptop.links.theirs(GRIZZLY) == Some(LinkSide::Off)
    })
    .await;
    laptop.take_messages(GRIZZLY, true, false).await.unwrap();
    until("grizzly's card is up", || {
        record(&grizzly, LAPTOP).asked_at.is_some()
    })
    .await;
    settle().await;
    watched.grizzly_sent();
    grizzly.take_messages(LAPTOP, true, false).await.unwrap();
    let after = record(&grizzly, LAPTOP);
    assert!(!after.paused && after.asked_at.is_none() && !after.asking);
    until("the laptop heard grizzly is on", || {
        laptop.links.theirs(GRIZZLY) == Some(LinkSide::On)
    })
    .await;
    settle().await;
    assert!(
        !watched
            .grizzly_sent()
            .iter()
            .any(|frame| frame == "ask_comms")
    );
}

/// Shield's second pass, S1 inverted: with both sides on and no ask of this
/// desk's open there, a linked desk saying `asked` and then `declined` moves
/// nothing here, however often it says it. Only a no to this desk's own
/// open ask turns this side off.
#[tokio::test]
async fn a_desk_never_asked_cannot_turn_this_side_off_by_saying_asked_then_declined() {
    let (laptop, grizzly) = pair("comms-never-asked");
    let features: Vec<String> = linked::FEATURES.iter().map(ToString::to_string).collect();
    for _ in 0..3 {
        for side in [LinkSide::On, LinkSide::Asked, LinkSide::Declined] {
            laptop
                .federation_roster(GRIZZLY, Vec::new(), features.clone(), Some(side))
                .unwrap();
        }
        settle().await;
        let after = record(&laptop, GRIZZLY);
        assert!(!after.paused && !after.ask_open, "{after:?}");
    }
    drop(grizzly);
}

/// Shield's second pass, S2 inverted, and S3: this desk restarted inside the
/// other desk's day after a no, so it holds no side for it. The person turns
/// this side on; the roster that opens the channel says `declined`, the ask
/// waits, unsent and kept, and this side stays on. When that desk's day is
/// over its side reads `off`, and the ask goes by itself, raising the card.
#[tokio::test]
async fn a_standing_no_holds_the_ask_until_its_day_ends_and_then_it_goes_by_itself() {
    let (laptop, grizzly) = pair("comms-standing-no");
    linked::update(&grizzly.log, LAPTOP, |record| {
        record.paused = true;
        record.declined_at = Some(now_ms() - 60 * 60 * 1000);
        true
    })
    .unwrap();
    assert_eq!(laptop.links.theirs(GRIZZLY), None);
    laptop.take_messages(GRIZZLY, false, false).await.unwrap();
    laptop.take_messages(GRIZZLY, true, false).await.unwrap();
    assert!(record(&laptop, GRIZZLY).asking);
    let watched = Watched::open(&laptop, &grizzly);
    until("the laptop heard the no still stands", || {
        laptop.links.theirs(GRIZZLY) == Some(LinkSide::Declined)
    })
    .await;
    laptop.forward_to(GRIZZLY);
    settle().await;
    let held = record(&laptop, GRIZZLY);
    assert!(!held.paused && held.asking, "{held:?}");
    assert!(
        !watched
            .laptop_sent()
            .iter()
            .any(|frame| frame == "ask_comms"),
        "nothing is asked while the no stands"
    );
    assert_eq!(record(&grizzly, LAPTOP).asked_at, None);

    // The day ends there: its side reads `off` at its next look.
    linked::update(&grizzly.log, LAPTOP, |record| {
        record.declined_at = Some(now_ms() - linked::ASK_AGAIN_AFTER_MS - 1);
        true
    })
    .unwrap();
    grizzly.links.nudge(LAPTOP);
    until("grizzly's card is up", || {
        record(&grizzly, LAPTOP).asked_at.is_some()
    })
    .await;
    assert!(
        watched
            .laptop_sent()
            .iter()
            .any(|frame| frame == "ask_comms")
    );
    until("the ask is open there", || {
        let now = record(&laptop, GRIZZLY);
        !now.asking && now.ask_open
    })
    .await;
    assert!(!record(&laptop, GRIZZLY).paused);
}
