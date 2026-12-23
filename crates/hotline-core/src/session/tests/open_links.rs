//! `open_link`: at once at this desk's desktop app, on a card's Yes away
//! from it. Every link here names a browser no computer has, so the desk
//! goes as far as choosing it and no test opens a real tab.

use super::cards::{heard_delivery, pending_human};
use super::*;

const NOWHERE: &str = "Zorblax Navigator";

/// The person's line, said from `app` (and another desk's window when
/// `desk` names one).
async fn said_from(room: &Arc<Room>, app: crate::contract::Client, desk: Option<&str>) {
    crate::wire::commands::PROMPT_CLIENT
        .scope(
            crate::wire::commands::PromptClient {
                app,
                desk: desk.map(str::to_string),
            },
            room.prompt("ada", "put ketch.run up on the Mac", None, None),
        )
        .await
        .unwrap();
}

fn cards(room: &Room) -> Vec<Value> {
    tape(room, "ada")
        .into_iter()
        .filter(|event| event["kind"] == "human_action")
        .collect()
}

/// Away from this desk, `open_link` opens nothing and raises one yes-or-no
/// card naming the host, the browser, the desk and the link. The person's
/// Yes has the desk open it, with no move by the teammate, and the teammate
/// is told how that went.
#[tokio::test]
async fn away_a_link_waits_for_a_yes_and_the_desk_opens_it() {
    let agents = Fake::new(Scripted::new(saying("a1", "ok")));
    let room = room("open-away", agents.clone());
    room.start("ada").await.unwrap();
    said_from(&room, crate::contract::Client::Phone, None).await;
    let epoch = crate::driver::CapabilityEpoch::default();
    let asked = TeammateTools::new(&room, "ada")
        .with_capability(epoch.lease())
        .call(
            "open_link",
            &json!({"url": "https://ketch.run/live?game=7", "browser": NOWHERE}),
        )
        .await
        .unwrap();
    assert!(asked.contains("nothing is open yet"), "{asked}");
    assert!(asked.contains("withdraw_request"), "{asked}");
    let action_id = pending_human(&room, "ada").await;
    let card = cards(&room).pop().unwrap();
    assert_eq!(card["question"], true, "a yes or a no, never typed words");
    assert!(card.get("typedAnswer").is_none(), "{card}");
    assert_eq!(
        card["reason"],
        format!(
            "Open ketch.run in {NOWHERE} on {}? https://ketch.run/live?game=7",
            crate::remote::desktop_name()
        )
    );
    assert!(
        !tape(&room, "ada")
            .iter()
            .any(|event| event["kind"] == "delivery"),
        "nothing was tried before the answer"
    );

    room.answer_human("ada", &action_id, HumanAnswer::Done, None)
        .unwrap();
    let delivery = heard_delivery(&room, "ada", 1).await;
    assert_eq!(delivery["cause"]["status"], "done");
    let told = delivery["text"].as_str().unwrap();
    assert!(
        told.starts_with("Hotline tried to open the link and nothing opened:"),
        "{told}"
    );
    assert!(told.contains(NOWHERE), "the desk went to open it: {told}");
    let heard = lock(&agents.driver.prompts).clone();
    assert!(
        heard
            .last()
            .unwrap()
            .contains("The person answered yes to your request"),
        "{heard:?}"
    );
}

/// The person's No opens nothing, and the teammate is told they said no.
#[tokio::test]
async fn a_no_opens_nothing_and_the_teammate_is_told() {
    let agents = Fake::new(Scripted::new(saying("a1", "ok")));
    let room = room("open-no", agents.clone());
    room.start("ada").await.unwrap();
    said_from(&room, crate::contract::Client::Desktop, Some("A")).await;
    let epoch = crate::driver::CapabilityEpoch::default();
    TeammateTools::new(&room, "ada")
        .with_capability(epoch.lease())
        .call(
            "open_link",
            &json!({"url": "https://ketch.run", "browser": NOWHERE}),
        )
        .await
        .unwrap();
    let action_id = pending_human(&room, "ada").await;
    room.answer_human("ada", &action_id, HumanAnswer::Declined, None)
        .unwrap();
    let delivery = heard_delivery(&room, "ada", 1).await;
    assert_eq!(delivery["cause"]["status"], "dismissed");
    assert_eq!(delivery["text"], "", "nothing was tried: {delivery}");
    assert!(
        lock(&agents.driver.prompts)
            .last()
            .unwrap()
            .contains("The person answered no to your request")
    );
}

/// At this desk's desktop app the link opens at once and no card is raised;
/// nothing but a full web link is handed on, away or here, nor asked about.
#[tokio::test]
async fn at_this_desk_a_link_opens_at_once_and_only_a_web_link_does() {
    let room = room("open-here", Fake::new(Scripted::new(Vec::new())));
    room.start("ada").await.unwrap();
    said_from(&room, crate::contract::Client::Desktop, None).await;
    let epoch = crate::driver::CapabilityEpoch::default();
    let tools = TeammateTools::new(&room, "ada").with_capability(epoch.lease());
    let chosen = tools
        .call(
            "open_link",
            &json!({"url": "https://ketch.run", "browser": NOWHERE}),
        )
        .await
        .unwrap_err();
    assert!(chosen.contains(NOWHERE), "it went to open it: {chosen}");
    assert_eq!(cards(&room), [] as [Value; 0]);
    said_from(&room, crate::contract::Client::Phone, None).await;
    for refused in ["file:///etc/passwd", "javascript:alert(1)", "ketch.run", ""] {
        let refused = tools
            .call("open_link", &json!({"url": refused}))
            .await
            .unwrap_err();
        assert!(refused.contains("http or https"), "{refused}");
    }
    assert_eq!(cards(&room), [] as [Value; 0]);
}

/// In a work thread the person's last line in that thread decides: a thread
/// they have not written in from this desk asks on a card in the thread,
/// and once they write there from this desk's desktop app it opens at once.
#[tokio::test]
async fn in_a_work_thread_the_persons_last_line_there_decides() {
    let room = room(
        "open-side",
        Fake::new(Scripted::turns(vec![Vec::new(), Vec::new()])),
    );
    let side = room.start_side("ada", "Find the stream").await.unwrap();
    let epoch = crate::driver::CapabilityEpoch::default();
    let tools = TeammateTools::new(&room, "ada")
        .for_work(side.side_id.clone())
        .with_capability(epoch.lease());
    let asked = tools
        .call(
            "open_link",
            &json!({"url": "https://ketch.run", "browser": NOWHERE}),
        )
        .await
        .unwrap();
    assert!(asked.contains("nothing is open yet"), "{asked}");
    let stream = room
        .log
        .load(&StreamId::of_thread(&room.work_thread(&side.side_id)).unwrap());
    let card = stream
        .iter()
        .find(|event| event["kind"] == "human_action")
        .expect("the card is in the thread");
    assert_eq!(card["question"], true);
    let action_id = card["actionId"].as_str().unwrap().to_string();
    room.answer_human("ada", &action_id, HumanAnswer::Declined, None)
        .unwrap();

    crate::wire::commands::PROMPT_CLIENT
        .scope(
            crate::wire::commands::PromptClient {
                app: crate::contract::Client::Desktop,
                desk: None,
            },
            room.prompt_side(&side.side_id, "open it in Zorblax", None),
        )
        .await
        .unwrap();
    let chosen = tools
        .call(
            "open_link",
            &json!({"url": "https://ketch.run", "browser": NOWHERE}),
        )
        .await
        .unwrap_err();
    assert!(chosen.contains(NOWHERE), "it went to open it: {chosen}");
    let cards = room
        .log
        .load(&StreamId::of_thread(&room.work_thread(&side.side_id)).unwrap())
        .into_iter()
        .filter(|event| event["kind"] == "human_action" && event["status"] == "pending")
        .count();
    assert_eq!(cards, 0, "no second card");
}
