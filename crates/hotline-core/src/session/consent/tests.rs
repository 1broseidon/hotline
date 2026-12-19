use super::*;
use crate::contract::{ComputerMount, FolderGrant, McpPolicy, PersonaComputer};
use crate::driver::{MessageKind, Update};
use crate::session::Room;
use crate::session::tests::{DeskKeys, Fake, Scripted, enrol, persona, scratch};
use crate::test_support::until;
use std::sync::Arc;

mod upgrade;

/// Bob as the person left him: workspace reach, one read-only folder, one
/// server granted, his computer on with one mount and one secret.
fn bob() -> Persona {
    let mut bob = persona("bob");
    bob.name = "Bob".into();
    bob.reach = Some(Reach::Workspace);
    bob.folders = Some(vec![FolderGrant {
        identity: None,
        path: "/srv/notes".into(),
        writable: false,
    }]);
    bob.mcp_policy = McpPolicy {
        mode: PolicyMode::Some,
        server_ids: vec!["docs".into()],
    };
    bob.computer = Some(PersonaComputer {
        workload: None,
        enabled: true,
        image: None,
        memory: None,
        cpus: None,
        pids: None,
        mounts: Some(vec![ComputerMount {
            host: "/srv/repo".into(),
            path: "/home/agent/repo".into(),
            readonly: true,
        }]),
    });
    bob.secrets = Some(vec!["NPM_TOKEN".into()]);
    bob
}

/// How Bob's access grew in `change`, if it did.
fn after(change: impl FnOnce(&mut Persona)) -> Option<AccessGrowth> {
    let previous = bob();
    let mut updated = bob();
    change(&mut updated);
    widened(&previous, &updated)
}

/// A change to Bob's record.
type Change = Box<dyn Fn(&mut Persona)>;

/// Each change that lets Bob touch more on the footing he stands on, by the
/// sentence that names it.
fn growths() -> Vec<(&'static str, Change, AccessGrowth)> {
    vec![
        (
            "workspace",
            Box::new(|bob: &mut Persona| bob.cwd = "/srv/elsewhere".into()),
            AccessGrowth::Workspace,
        ),
        (
            "folder",
            Box::new(|bob: &mut Persona| {
                bob.folders.as_mut().unwrap().push(FolderGrant {
                    identity: None,
                    path: "/srv/books".into(),
                    writable: false,
                });
            }),
            AccessGrowth::Folder,
        ),
        (
            "writable folder",
            Box::new(|bob: &mut Persona| bob.folders.as_mut().unwrap()[0].writable = true),
            AccessGrowth::Folder,
        ),
        (
            "mount",
            Box::new(|bob: &mut Persona| {
                bob.computer
                    .as_mut()
                    .unwrap()
                    .mounts
                    .as_mut()
                    .unwrap()
                    .push(ComputerMount {
                        host: "/srv/media".into(),
                        path: "/home/agent/media".into(),
                        readonly: true,
                    });
            }),
            AccessGrowth::Folder,
        ),
        (
            "login",
            Box::new(|bob: &mut Persona| bob.secrets.as_mut().unwrap().push("AWS_KEY".into())),
            AccessGrowth::Secret,
        ),
        (
            "tool server",
            Box::new(|bob: &mut Persona| bob.mcp_policy.server_ids.push("mail".into())),
            AccessGrowth::McpServer,
        ),
    ]
}

#[test]
fn each_growth_of_the_recipients_access_on_its_footing_is_named() {
    for (what, change, grew) in growths() {
        assert_eq!(after(change), Some(grew), "{what}");
    }
    assert_eq!(
        after(|bob| bob.mcp_policy.mode = PolicyMode::All),
        Some(AccessGrowth::McpServer),
        "every server granted"
    );
    let mut off = bob();
    off.computer.as_mut().unwrap().enabled = false;
    assert_eq!(
        widened(&off, &bob()),
        Some(AccessGrowth::Computer),
        "the computer turned on"
    );
}

#[test]
fn always_warns_on_granting_all_without_local_servers_but_not_narrowing_to_a_shared_one() {
    let log = scratch("shared-always");
    let mut none = bob();
    none.mcp_policy = McpPolicy {
        mode: PolicyMode::None,
        server_ids: vec![format!(
            "space:studio:{}:12345678-1234-4123-8123-123456789abc",
            "a".repeat(64)
        )],
    };
    enrol(&log, &none);
    grant(&log, "ada", "bob", "hotline").unwrap();
    let before = log.load(&StreamId::Room);
    let mut all = none.clone();
    all.mcp_policy.mode = PolicyMode::All;
    let mut selected = none.clone();
    selected.mcp_policy.mode = PolicyMode::Some;
    for (from, to) in [(&none, &all), (&none, &selected), (&selected, &all)] {
        assert_eq!(
            told(&before, from, to),
            Some(AlwaysTold {
                senders: vec!["ada".into()],
                grew: AccessGrowth::McpServer,
            })
        );
    }
    assert_eq!(told(&before, &all, &selected), None);
    assert_eq!(told(&before, &all, &all), None);
}

#[test]
fn a_new_agent_or_whole_machine_is_a_new_footing_not_a_growth() {
    assert_eq!(after(|bob| bob.reach = Some(Reach::Machine)), None);
    assert_eq!(after(|bob| bob.backend_id = "claude-acp".into()), None);
    let mut moved = bob();
    assert_eq!(footing(&moved), "hotline");
    moved.reach = Some(Reach::Machine);
    assert_eq!(footing(&moved), "hotline+machine");
    moved.backend_id = "claude-acp".into();
    assert_eq!(footing(&moved), "claude-acp");
}

/// "Whole machine on other desks" on a teammate on another agent is its
/// `reach`, and reaches only other desks: turning it on or off moves no
/// footing here, so no Always given to it is suspended.
#[test]
fn whole_machine_on_other_desks_moves_no_footing_for_another_agent() {
    let mut goldie = bob();
    goldie.backend_id = "claude-acp".into();
    let before = footing(&goldie);
    for reach in [Some(Reach::Machine), Some(Reach::Workspace), None] {
        let mut changed = goldie.clone();
        changed.reach = reach;
        assert_eq!(footing(&changed), before);
    }
}

/// Five teammates on the owner's desk run on Claude Code with a leftover
/// `reach: machine` from Hotline Agent: on another agent it means nothing.
#[test]
fn a_leftover_reach_machine_on_another_agent_changes_no_footing() {
    let mut left = bob();
    left.backend_id = "claude-acp".into();
    left.reach = Some(Reach::Machine);
    let mut clean = left.clone();
    clean.reach = None;
    assert_eq!(footing(&left), footing(&clean));
    assert_eq!(footing(&left), "claude-acp");
}

#[test]
fn nothing_that_leaves_the_recipient_reaching_as_far_is_told() {
    assert_eq!(after(|bob| bob.goal = "Something else.".into()), None);
    assert_eq!(after(|bob| bob.model_id = Some("gpt".into())), None);
    assert_eq!(after(|bob| bob.mode_id = Some("plan".into())), None);
    assert_eq!(after(|bob| bob.effort_id = Some("high".into())), None);
    assert_eq!(after(|bob| bob.name = "Robert".into()), None);
    assert_eq!(after(|bob| bob.folders = None), None, "a folder removed");
    assert_eq!(
        after(|bob| bob.computer.as_mut().unwrap().enabled = false),
        None
    );
    assert_eq!(
        after(|bob| bob.mcp_policy.mode = PolicyMode::None),
        None,
        "servers taken away"
    );
    assert_eq!(
        after(|bob| bob.computer.as_mut().unwrap().memory = Some("8g".into())),
        None
    );
}

/// What the person is told of each growth while Ada and Cy hand Bob work
/// unasked: both their names, and no record is taken away. With no Always
/// in force, nothing is told.
#[test]
fn growing_access_keeps_an_always_in_force_and_tells_who_hands_it_work() {
    for (what, change, grew) in growths() {
        let log = scratch(&format!("told-{}", what.replace(' ', "-")));
        let previous = bob();
        enrol(&log, &previous);
        grant(&log, "ada", "bob", "hotline").unwrap();
        grant(&log, "cy", "bob", "hotline").unwrap();
        // Dee's was given on Claude Code: suspended here, so not told.
        grant(&log, "dee", "bob", "claude-acp").unwrap();
        let before = log.load(&StreamId::Room);
        let mut updated = previous.clone();
        change(&mut updated);
        assert_eq!(
            told(&before, &previous, &updated),
            Some(AlwaysTold {
                senders: vec!["ada".into(), "cy".into()],
                grew,
            }),
            "{what}"
        );
        let room = log.load(&StreamId::Room);
        assert_eq!(room, before, "{what}: nothing is written");
        assert!(in_force(&room, "ada", "bob", "hotline"), "{what}");

        let quiet = scratch(&format!("untold-{}", what.replace(' ', "-")));
        enrol(&quiet, &previous);
        grant(&quiet, "dee", "bob", "claude-acp").unwrap();
        assert_eq!(
            told(&quiet.load(&StreamId::Room), &previous, &updated),
            None,
            "{what}: no Always in force, no line"
        );
    }
}

/// An Always given on Hotline Agent with its own folders does not cover
/// Whole machine, and one given with Whole machine covers only that.
#[test]
fn an_always_given_on_hotline_does_not_cover_hotline_with_the_whole_machine() {
    let log = scratch("consent-footings");
    grant(&log, "ada", "bob", "hotline").unwrap();
    let room = log.load(&StreamId::Room);
    assert!(in_force(&room, "ada", "bob", "hotline"));
    assert!(!in_force(&room, "ada", "bob", "hotline+machine"));
    grant(&log, "ada", "bob", "hotline+machine").unwrap();
    let room = log.load(&StreamId::Room);
    assert!(in_force(&room, "ada", "bob", "hotline"));
    assert!(in_force(&room, "ada", "bob", "hotline+machine"));
    assert!(!in_force(&room, "bob", "ada", "hotline"), "one direction");
}

/// Revoke takes every footing; a later Always starts from its own footing
/// alone. Both count the moment they are written and after compaction.
#[test]
fn revoke_removes_every_footing_at_once_and_after_compaction() {
    let log = scratch("consent-revoke");
    grant(&log, "ada", "bob", "claude-acp").unwrap();
    grant(&log, "ada", "bob", "codex-acp").unwrap();
    let covered = |footing: &str| in_force(&log.load(&StreamId::Room), "ada", "bob", footing);
    assert!(covered("claude-acp") && covered("codex-acp"));

    assert!(revoke(&log, "ada", "bob").unwrap());
    assert!(
        !covered("claude-acp") && !covered("codex-acp"),
        "before compaction"
    );
    log.compact(&StreamId::Room).unwrap();
    assert!(
        !covered("claude-acp") && !covered("codex-acp"),
        "after compaction"
    );
    assert!(!revoke(&log, "ada", "bob").unwrap(), "nothing left to take");

    grant(&log, "ada", "bob", "codex-acp").unwrap();
    log.compact(&StreamId::Room).unwrap();
    assert!(covered("codex-acp"));
    assert!(!covered("claude-acp"), "Revoke's footings do not come back");
}

/// A field a newer build wrote on the record stays through this build's
/// grant and its Revoke.
#[test]
fn a_field_a_newer_build_wrote_on_an_always_is_kept() {
    let log = scratch("consent-newer");
    log.append(
        &StreamId::Room,
        &json!({"kind": INFORMED, "id": "collaboration:ada:bob", "from": "ada", "to": "bob",
            "footings": ["claude-acp", {"agent": "codex-acp", "since": 3}], "scope": "all"}),
    )
    .unwrap();
    let line = || {
        record(&log.load(&StreamId::Room), "ada", "bob")
            .cloned()
            .unwrap()
    };
    assert!(in_force(
        &log.load(&StreamId::Room),
        "ada",
        "bob",
        "claude-acp"
    ));
    grant(&log, "ada", "bob", "cursor").unwrap();
    assert_eq!(line()["scope"], "all");
    assert_eq!(
        line()["footings"],
        json!(["claude-acp", {"agent": "codex-acp", "since": 3}, "cursor"])
    );
    revoke(&log, "ada", "bob").unwrap();
    assert_eq!(line()["scope"], "all");
    assert_eq!(line()["deleted"], true);
}

/// Deleting either teammate, or unlinking the sender's desk, leaves no live
/// record naming them.
#[test]
fn deleting_either_teammate_or_unlinking_the_senders_desk_leaves_no_live_record() {
    let log = scratch("consent-forget");
    grant(&log, "ada", "bob", "hotline").unwrap();
    grant(&log, "bob", "cy", "hotline").unwrap();
    grant(&log, "cy", "dee", "hotline").unwrap();
    grant(&log, "laptop/lou", "dee", "hotline").unwrap();
    forget(&log, "bob");
    forget_where(&log, |id| id.starts_with("laptop/")).unwrap();
    let room = log.load(&StreamId::Room);
    let live: Vec<&str> = room
        .iter()
        .filter(|event| event["kind"] == INFORMED && live(event))
        .filter_map(|event| event["id"].as_str())
        .collect();
    assert_eq!(live, ["collaboration:cy:dee"]);
}

/// An unlinked desk's Always are forgotten from the room read whole: over a
/// room with a line that cannot be read, the forget is an error before it
/// writes anything, so the link's end is not taken as done.
#[test]
fn an_unlinked_desks_always_is_not_forgotten_over_a_room_that_cannot_be_read_whole() {
    let log = scratch("consent-forget-strict");
    grant(&log, "laptop/lou", "dee", "hotline").unwrap();
    let mut room = std::fs::OpenOptions::new()
        .append(true)
        .open(crate::paths::room_path(log.root()))
        .unwrap();
    std::io::Write::write_all(&mut room, b"{\"kind\":\"persona\",\"id\":\"torn\n").unwrap();
    assert!(forget_where(&log, |id| id.starts_with("laptop/")).is_err());
    assert!(standing(&log.load(&StreamId::Room), "laptop/lou", "dee"));
}

#[test]
fn the_card_that_asks_again_says_where_it_was_allowed_and_where_the_receiver_is() {
    let root = scratch("consent-again-words");
    let mut dude = bob();
    dude.name = "The Dude".into();
    dude.backend_id = "codex-acp".into();
    assert_eq!(
        asked_again_words(root.root(), &dude, &["claude-acp".into()]),
        "You allowed this while The Dude ran on Claude Code. It runs on Codex now."
    );
    dude.backend_id = "hotline".into();
    dude.reach = Some(Reach::Machine);
    assert_eq!(
        asked_again_words(root.root(), &dude, &["hotline".into()]),
        "You allowed this while The Dude had Whole machine off. It has it on now."
    );
    assert_eq!(
        asked_again_words(
            root.root(),
            &dude,
            &["claude-acp".into(), "codex-acp".into()]
        ),
        "You allowed this while The Dude ran on Claude Code or Codex. It runs on Hotline Agent now."
    );
}

fn finished() -> Vec<Update> {
    vec![
        Update::Message {
            kind: MessageKind::Agent,
            id: "built".into(),
            text: "Built it.".into(),
        },
        Update::Turn {
            stop_reason: "end_turn".into(),
            usage: None,
        },
    ]
}

/// Ada, with her own folders, and Bob on `bob_on` (`hotline` with the
/// whole machine, or another agent), so Ada handing Bob work needs the
/// person's word.
fn room_of_two(name: &str, bob_on: &str) -> Arc<Room> {
    let log = scratch(name);
    let mut ada = persona("ada");
    ada.reach = Some(Reach::Workspace);
    enrol(&log, &ada);
    let mut bob = bob();
    bob.backend_id = bob_on.to_string();
    bob.reach = Some(Reach::Machine);
    enrol(&log, &bob);
    room_on(log)
}

/// A room on `log` with no container runtime: Bob's computer fails at once.
/// Where one is installed it would be pulled, and that pull outlives the
/// room it started in, which then takes up the next room's handoffs from
/// the log.
fn room_on(log: crate::log::Log) -> Arc<Room> {
    Room::with_agents_and_computers(
        log,
        Arc::new(DeskKeys),
        Fake::new(Scripted::new(finished())),
        crate::computer::Computer::with_path(std::env::temp_dir().join("no-runtime")),
    )
}

/// Bob's settings changed as the person changes them: under the policy
/// lock, his authority closed before the write and opened again after, as
/// a move to another agent or Whole machine does.
async fn change_bob(room: &Arc<Room>, change: impl FnOnce(&mut Persona)) {
    {
        let policy = room.policy_update_lock();
        let _held = policy.lock().await;
        room.invalidate("bob").unwrap();
        let mut bob = room.persona("bob").unwrap();
        change(&mut bob);
        crate::room::append_persona(&room.log, &bob).unwrap();
    }
    room.reattach("bob").await.unwrap();
}

/// Ada sends Bob an item wanting `wants`: what the send says, when it
/// needed no card, else the id of the item held for one.
async fn send(room: &Arc<Room>, title: &str, wants: &str) -> Value {
    crate::session::tests::send_past_card(
        room,
        "ada",
        json!({"to": ["bob"], "title": title, "message": title, "wants": wants}),
    )
    .await
    .unwrap()
}

fn landed(sent: &Value) -> bool {
    sent["delivery"] == "Bob: in inbox"
}

/// The first-contact card waiting on Ada's tape, if one is.
fn open_card(room: &Room) -> Option<Value> {
    room.tape("ada")
        .into_iter()
        .find(|event| event["kind"] == "permission" && event.get("decision").is_none())
}

async fn card(room: &Room) -> Value {
    until("the card asks", || open_card(room).is_some()).await;
    open_card(room).unwrap()
}

async fn answer(room: &Room, option: &str) {
    let card = card(room).await;
    room.answer_permission("ada", card["requestId"].as_str().unwrap(), option)
        .await
        .unwrap();
}

fn cards(room: &Room) -> usize {
    room.tape("ada")
        .iter()
        .filter(|event| event["kind"] == "permission")
        .count()
}

/// Always on Claude Code; Bob moves to Codex, so a send is held and its
/// card says why it asks again; Bob moves back, and a send lands with no
/// card.
#[tokio::test]
async fn an_always_is_suspended_on_another_agent_and_back_in_force_on_return() {
    let room = room_of_two("always-suspended", "claude-acp");
    let first = send(&room, "One", "work").await;
    assert!(!landed(&first));
    answer(&room, "allow_always").await;
    until("the first lands", || {
        !crate::store::inbox::of(&room.log, "bob")[0].held
    })
    .await;

    change_bob(&room, |bob| bob.backend_id = "codex-acp".into()).await;
    let held = send(&room, "Two", "work").await;
    assert!(!landed(&held), "{held}");
    let asked = card(&room).await;
    assert_eq!(
        asked["title"],
        "Ada is asking Bob for work\n\nYou allowed this while Bob ran on Claude Code. It runs on Codex now. Bob runs on Codex and works with its own access."
    );
    answer(&room, "deny").await;

    change_bob(&room, |bob| bob.backend_id = "claude-acp".into()).await;
    let before = cards(&room);
    assert!(landed(&send(&room, "Three", "work").await));
    assert_eq!(cards(&room), before, "no card on return");
}

/// Always answered on a second agent adds it: both are covered from then
/// on, whichever Bob moves to.
#[tokio::test]
async fn an_always_on_a_second_agent_covers_both_from_then_on() {
    let room = room_of_two("always-two-agents", "claude-acp");
    send(&room, "One", "work").await;
    answer(&room, "allow_always").await;
    change_bob(&room, |bob| bob.backend_id = "codex-acp".into()).await;
    send(&room, "Two", "work").await;
    answer(&room, "allow_always").await;
    let asked = cards(&room);
    for (round, agent) in ["claude-acp", "codex-acp", "claude-acp"]
        .into_iter()
        .enumerate()
    {
        change_bob(&room, |bob| bob.backend_id = agent.into()).await;
        let sent = send(&room, &format!("Again {round}"), "work").await;
        assert!(landed(&sent), "{agent}: {sent}");
    }
    assert_eq!(cards(&room), asked);
    assert_eq!(
        always_for(
            &room.log.load(&StreamId::Room),
            &room.persona("bob").unwrap()
        ),
        [AlwaysGrant {
            from: "ada".into(),
            footings: vec!["claude-acp".into(), "codex-acp".into()],
            in_force: true,
        }]
    );
}

/// Hotline Agent with Whole machine on: Always, then Whole machine off and
/// on again, and no card asks.
#[tokio::test]
async fn an_always_with_whole_machine_holds_through_off_and_on_again() {
    let room = room_of_two("always-machine", "hotline");
    send(&room, "One", "work").await;
    answer(&room, "allow_always").await;
    change_bob(&room, |bob| bob.reach = Some(Reach::Workspace)).await;
    change_bob(&room, |bob| bob.reach = Some(Reach::Machine)).await;
    let asked = cards(&room);
    assert!(landed(&send(&room, "Two", "work").await));
    assert_eq!(cards(&room), asked);
}

/// A question and a work item pass the same check: both are held for the
/// card with no Always, and both land with one.
#[tokio::test]
async fn a_question_and_a_work_item_pass_and_fail_the_same_check() {
    let room = room_of_two("always-one-check", "claude-acp");
    for wants in ["answer", "work"] {
        assert!(!landed(&send(&room, wants, wants).await), "{wants}");
        answer(&room, "deny").await;
    }
    room.allow_sender("bob", "ada").unwrap();
    for wants in ["answer", "work"] {
        assert!(landed(&send(&room, wants, wants).await), "{wants}");
    }
}

/// An Always is not authority a reattach, a sign-out or a restart ends:
/// after Ada's and Bob's sessions are reattached, every session reattached
/// as an MCP sign-out does, and the desk restarted with its room stream
/// compacted, Ada's handoff runs without a card.
#[tokio::test]
async fn an_always_grant_survives_reattaches_a_sign_out_and_a_restart() {
    let room = room_of_two("consent-survives", "hotline");
    room.allow_sender("bob", "ada").unwrap();
    room.start("ada").await.unwrap();
    room.start("bob").await.unwrap();
    room.reattach("bob").await.unwrap();
    room.reattach("ada").await.unwrap();
    room.invalidate_all().unwrap();
    room.reattach_all().await.unwrap();
    let log = room.log.clone();
    drop(room);
    log.compact(&StreamId::Room).unwrap();

    let room = room_on(log.clone());
    assert!(landed(&send(&room, "One", "work").await));
    assert!(open_card(&room).is_none(), "no card asked again");
}
