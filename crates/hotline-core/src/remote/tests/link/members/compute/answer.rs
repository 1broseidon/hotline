//! A Space computer's tool answers across a real encrypted link, when they
//! are larger than one of its packets.
use super::screen::{Trial, canned, unknown_action};
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

const PACKET: usize = 640 * 1024;
const PART: usize = 480 * 1024;
const LARGEST: usize = 16 * 1024 * 1024;
const TOO_LARGE: &str = "The computer’s answer was over 16 MB, more than crosses between desks at once. Ask for less, or have it saved to a file.";

fn call(id: u64, tool: &str, arguments: Value) -> Vec<u8> {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":tool,"arguments":arguments}})
        .to_string()
        .into_bytes()
}

/// The status, content type and whole body the teammate's session is given.
async fn answered(route: &ComputeRoute, body: &[u8]) -> (u16, String, Vec<u8>) {
    let reply = route
        .dispatch(&Method::POST, &HeaderMap::new(), body)
        .await
        .unwrap();
    let kind = reply.headers()["content-type"].to_str().unwrap().to_owned();
    let status = reply.status().as_u16();
    let bytes = axum::body::to_bytes(reply.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, kind, bytes.to_vec())
}

/// A tool's failed result that says `reason`, as the session reads it.
fn told(id: u64, reason: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":reason}],"isError":true}})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_larger_than_a_packet_arrives_whole_and_one_over_the_bound_says_so() {
    let t = Trial::new().await;
    let waiting = || t.host.remote.answers_waiting(&t.work);
    for (id, size, events) in [
        (1, 300, false),
        (2, 300, true),
        (3, PACKET, false),
        (4, PACKET + 1, false),
        (5, PART * 2, false),
        (6, 1536 * 1024, false),
        (7, 1536 * 1024, true),
        (8, LARGEST, false),
    ] {
        let asked = call(id, "answer", json!({"size":size,"events":events}));
        let (status, kind, bytes) = answered(&t.route, &asked).await;
        let expected = if events {
            "text/event-stream"
        } else {
            "application/json"
        };
        assert_eq!((status, kind.as_str()), (200, expected), "{size} bytes");
        assert_eq!(bytes.len(), size);
        assert!(
            bytes == canned(&json!(id), size, events),
            "{size} bytes arrived changed"
        );
        assert_eq!(waiting(), (0, 0), "after {size} bytes");
    }
    // One byte more than crosses is a sentence, not a desk gone quiet.
    let asked = call(9, "answer", json!({"size":LARGEST + 1}));
    let (status, kind, bytes) = answered(&t.route, &asked).await;
    assert_eq!((status, kind.as_str()), (200, "application/json"));
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        told(9, TOO_LARGE)
    );
    assert_eq!(waiting(), (0, 0));
    // So is a request larger than one packet, which never leaves the desk.
    let asked = call(10, "answer", json!({"size":1,"pad":"x".repeat(PACKET)}));
    let (status, _, bytes) = answered(&t.route, &asked).await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        told(
            10,
            "That request is over 640 KB, more than a Space computer takes at once."
        )
    );
    // What the computer's own tool refuses reaches the teammate as the
    // computer said it.
    let (status, _, bytes) = answered(
        &t.route,
        &call(11, "browser", json!({"action":"screenshot"})),
    )
    .await;
    assert_eq!(status, 200);
    assert!(bytes == unknown_action(&json!(11)));
    t.runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_rest_of_an_answer_ends_with_its_computer_and_only_its_controller_takes_it() {
    let t = Trial::new().await;
    let host = &t.host.remote;
    let size = PART * 3;
    let raw = |route: &ComputeRoute, who: &str, action: Value| {
        let links = t.home.room.links();
        let demand = json!({
            "authority": {"root":t.root,"home":t.me,"host":t.pin},
            "action": action,
        });
        let params = json!({
            "target": t.pin.desk, "teammate": who, "turn": t.work,
            "request": {"jsonrpc":"2.0","id":Uuid::new_v4().to_string(),"method":"hotline/computer","params":demand},
        });
        let (to, _) = (t.pin.desk.clone(), route);
        async move { links.call(&to, "federation.mcp", params).await }
    };
    // The first part of an answer, taken as a controller takes it.
    let begin = |route: &ComputeRoute| {
        let packet = json!({"close":false,"session":null,"version":null,
            "data":STANDARD.encode(call(1, "answer", json!({"size":size})))});
        let asked = raw(
            route,
            "ada",
            json!({"action":"request","handle":route.fixture_handle(),"packet":packet}),
        );
        async move {
            let payload = asked.await.unwrap()["result"]["payload"].take();
            assert_eq!(payload["rest"]["size"], size);
            assert_eq!(
                STANDARD.decode(payload["data"].as_str().unwrap()).unwrap(),
                canned(&json!(1), size, false)[..PART]
            );
            payload["rest"]["answer"].as_str().unwrap().to_owned()
        }
    };
    let rest = |route: &ComputeRoute, who: &str, answer: &str, offset: usize| {
        raw(
            route,
            who,
            json!({"action":"rest","handle":route.fixture_handle(),"answer":answer,"offset":offset}),
        )
    };
    let refused = |answer: Result<Value, crate::linked::CallError>| {
        assert!(
            matches!(answer, Err(crate::linked::CallError::Refused(_))),
            "{answer:?}"
        );
    };

    let answer = begin(&t.route).await;
    assert_eq!(host.answers_waiting(&t.work), (1, size));
    // Another teammate, another handle and a part past the end are refused,
    // and none of them costs the controller its answer.
    refused(rest(&t.route, "bob", &answer, PART).await);
    refused(rest(&t.route, "ada", &Uuid::new_v4().to_string(), PART).await);
    refused(rest(&t.route, "ada", &answer, size).await);
    let second = rest(&t.route, "ada", &answer, PART).await.unwrap();
    assert_eq!(
        STANDARD
            .decode(second["result"]["payload"]["data"].as_str().unwrap())
            .unwrap(),
        canned(&json!(1), size, false)[PART..PART * 2]
    );
    assert_eq!(host.answers_waiting(&t.work), (1, size));
    // The part that reaches the end is the last.
    assert!(rest(&t.route, "ada", &answer, PART * 2).await.is_ok());
    assert_eq!(host.answers_waiting(&t.work), (0, 0));
    refused(rest(&t.route, "ada", &answer, PART * 2).await);
    // As many as may wait are kept; one more is a sentence, and they stay.
    let mut answer = String::new();
    for _ in 0..4 {
        answer = begin(&t.route).await;
    }
    let asked = call(2, "answer", json!({"size":size}));
    let (_, _, crowded) = answered(&t.route, &asked).await;
    assert!(
        String::from_utf8(crowded)
            .unwrap()
            .contains("too many large answers")
    );
    assert_eq!(host.answers_waiting(&t.work), (4, size * 4));

    // Stopped by the desk that controls it.
    t.home.room.computer_stop("ada").await.unwrap();
    assert_eq!(host.answers_waiting(&t.work), (0, 0));
    refused(rest(&t.route, "ada", &answer, PART).await);
    // Paused on the host.
    let second = t.home.remote.computer_route(&t.ada, &t.work).await.unwrap();
    refused(rest(&second, "ada", &answer, PART).await);
    let answer = begin(&second).await;
    host.pause_hosted(&t.work).await.unwrap();
    assert_eq!(host.answers_waiting(&t.work), (0, 0));
    refused(rest(&second, "ada", &answer, PART).await);
    host.resume_hosted(&t.work).await.unwrap();
    // The offer withdrawn.
    let third = t.home.remote.computer_route(&t.ada, &t.work).await.unwrap();
    let answer = begin(&third).await;
    host.offer_space(&t.root, false).await.unwrap();
    assert_eq!(host.answers_waiting(&t.work), (0, 0));
    refused(rest(&third, "ada", &answer, PART).await);
    host.offer_space(&t.root, true).await.unwrap();
    // A new generation of the link.
    let fourth = t.home.remote.computer_route(&t.ada, &t.work).await.unwrap();
    let answer = begin(&fourth).await;
    let links = t.home.room.links();
    let generation = links.live_generation(&t.pin.desk).unwrap();
    links.reopen(&t.pin.desk);
    until("the link is a new one", || {
        links
            .live_generation(&t.pin.desk)
            .is_some_and(|live| live != generation)
            && host.answers_waiting(&t.work) == (0, 0)
    })
    .await;
    assert!(rest(&fourth, "ada", &answer, PART).await.is_err());
    t.runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_controller_from_before_parts_is_told_its_desk_needs_an_update() {
    let t = Trial::new().await;
    let links = t.host.room.links();
    let home = id(&t.home);
    let older = linked::FEATURES
        .iter()
        .filter(|feature| **feature != linked::SPACE_ANSWER)
        .map(|feature| (*feature).to_owned())
        .collect();
    let roster = links.roster(&home).unwrap();
    links.set_roster(&home, roster, older, Some(crate::contract::LinkSide::On));
    // What fits one packet is answered as it always was.
    let asked = call(1, "answer", json!({"size":PACKET}));
    assert!(answered(&t.route, &asked).await.2 == canned(&json!(1), PACKET, false));
    // What does not is one packet too: a sentence that desk can read.
    let asked = call(2, "answer", json!({"size":PACKET + 1}));
    let (status, kind, bytes) = answered(&t.route, &asked).await;
    assert_eq!((status, kind.as_str()), (200, "application/json"));
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        told(
            2,
            "The computer’s answer was too large for the desk this teammate lives on. That desk needs a Hotline update to take it."
        )
    );
    assert_eq!(t.host.remote.answers_waiting(&t.work), (0, 0));
    t.runtime.abort();
}
