//! "Let teammates on other desks work here", over a real sealed link: the
//! switch, the one card, its three answers, and what ends Always allow.
use super::*;
use crate::contract::{DeskAnswer, DeskAsk};
use crate::hands::{
    COMMAND_TOO_LONG, WORK_COOLING, WORK_DENIED, WORK_LEFT, WORK_OFF, WORK_OWN_FILES,
    WORK_UNANSWERED,
};

const MARK: &str = "ran.txt";

impl Trial {
    /// Studio with the switch on, and its home folder a scratch folder so
    /// no command or file of a test touches the real one.
    async fn working() -> Self {
        let t = Self::new().await;
        t.studio.remote.set_work_home(t.project.path());
        assert!(t.studio.remote.desk_work(Some(true)).unwrap());
        t
    }

    /// The whole-computer entry `use_desk` lists for Studio, if it does.
    async fn computer(&self, tools: &TeammateTools) -> Option<String> {
        let listed = tools
            .call("use_desk", &json!({"action":"list"}))
            .await
            .unwrap();
        let listed: Value = serde_json::from_str(&listed).unwrap();
        listed["desks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["computer"] == true && entry["desk"] == id(&self.studio))
            .map(|entry| entry["grant"].as_str().unwrap().to_string())
    }

    fn run(&self, grant: &str, command: &str) -> Value {
        json!({"action":"run","desk":id(&self.studio),"grant":grant,"command":command})
    }

    fn cards(&self) -> Vec<DeskAsk> {
        self.studio.remote.watch_asks().borrow().clone()
    }

    async fn card(&self) -> DeskAsk {
        until("a card is waiting", || !self.cards().is_empty()).await;
        self.cards().remove(0)
    }

    fn ran(&self) -> String {
        fs::read_to_string(self.project.path().join(MARK)).unwrap_or_default()
    }
}

fn spawn(tools: &TeammateTools, args: Value) -> tokio::task::JoinHandle<Result<String, String>> {
    let tools = tools.clone();
    tokio::spawn(async move { tools.call("use_desk", &args).await })
}

/// Asks to run [`APPEND`], gives the card `answer`, and returns the result.
async fn answered(
    t: &Trial,
    tools: &TeammateTools,
    grant: &str,
    answer: DeskAnswer,
) -> Result<String, String> {
    let asked = spawn(tools, t.run(grant, APPEND));
    let card = t.card().await;
    t.studio.remote.answer_work(&card.id, answer).unwrap();
    asked.await.unwrap()
}

const APPEND: &str = "printf x >> ran.txt";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_switch_is_off_until_the_person_turns_it_on_and_off_refuses_in_one_sentence() {
    let t = Trial::new().await;
    t.studio.remote.set_work_home(t.project.path());
    let tools = t.begin().await;
    assert!(!t.studio.remote.desk_work(None).unwrap());
    assert_eq!(t.computer(&tools).await, None);
    assert!(t.studio.remote.desk_work(Some(true)).unwrap());
    let grant = t.computer(&tools).await.expect("offered once on");
    assert!(!t.studio.remote.desk_work(Some(false)).unwrap());
    assert_eq!(t.computer(&tools).await, None);
    let refused = tools.call("use_desk", &t.run(&grant, APPEND)).await;
    assert!(refused.unwrap_err().starts_with(WORK_OFF));
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    // Turning it off while a card waits ends the card and runs nothing.
    t.studio.remote.desk_work(Some(true)).unwrap();
    let asked = spawn(&tools, t.run(&grant, APPEND));
    t.card().await;
    t.studio.remote.desk_work(Some(false)).unwrap();
    assert!(asked.await.unwrap().unwrap_err().starts_with(WORK_OFF));
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    // A server has no person at it to ask, and is never worked on this way.
    let server = server("cleo", "Cleo").await;
    assert!(server.remote.desk_work(Some(true)).is_err());
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_ask_raises_one_card_and_allow_once_runs_only_what_it_showed() {
    let t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    let first = spawn(&tools, t.run(&grant, APPEND));
    let card = t.card().await;
    assert_eq!(
        (
            card.name.as_str(),
            card.action.as_str(),
            card.text.as_str(),
            card.more
        ),
        ("Bob", "run", APPEND, 0)
    );
    assert_eq!(card.desk_id, id(&t.home));
    // A second ask waits on the same card.
    let second = spawn(&tools, t.run(&grant, "printf y >> ran.txt"));
    until("the second ask joined the card", || {
        t.cards().first().is_some_and(|card| card.more == 1)
    })
    .await;
    assert_eq!(t.cards().len(), 1);
    assert_eq!(t.cards()[0].id, card.id);
    assert_eq!(t.ran(), "");
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Once)
        .unwrap();
    let output: Value = serde_json::from_str(&first.await.unwrap().unwrap()).unwrap();
    assert_eq!(output["action"], "run");
    assert_eq!(t.ran(), "x");
    // The same answer cannot be given twice, and the next operation asks again.
    assert!(
        t.studio
            .remote
            .answer_work(&card.id, DeskAnswer::Once)
            .is_err()
    );
    let next = t.card().await;
    assert_ne!(next.id, card.id);
    assert_eq!((next.text.as_str(), next.more), ("printf y >> ran.txt", 0));
    t.studio
        .remote
        .answer_work(&next.id, DeskAnswer::Deny)
        .unwrap();
    assert!(second.await.unwrap().unwrap_err().starts_with(WORK_DENIED));
    assert_eq!(t.ran(), "x");
    // For a minute after a Deny the same teammate raises no card.
    let soon = tools.call("use_desk", &t.run(&grant, APPEND)).await;
    assert!(soon.unwrap_err().starts_with(WORK_COOLING));
    assert_eq!(t.cards(), []);
    // Deny keeps no memory past that: a later ask raises a card again.
    t.studio.remote.a_minute_later();
    let third = spawn(&tools, t.run(&grant, APPEND));
    let again = t.card().await;
    t.studio
        .remote
        .answer_work(&again.id, DeskAnswer::Once)
        .unwrap();
    assert!(third.await.unwrap().is_ok());
    assert_eq!(t.ran(), "xx");
    assert_eq!(t.studio.remote.desk_access().unwrap().always, []);
    // Recent activity says what ran and by whom. An ask the person did
    // not allow left no record at all.
    let recent = t.studio.remote.desk_access().unwrap().recent;
    assert_eq!(recent.len(), 2);
    let mut texts: Vec<&str> = recent
        .iter()
        .filter_map(|row| row.text.as_deref())
        .collect();
    texts.sort_unstable();
    assert_eq!(texts, [APPEND, APPEND]);
    // The asking desk's own journal has the ids and never the command.
    let theirs = std::fs::read(t.home.room.log().root().join("desk-operations.sqlite3")).unwrap();
    assert!(
        !theirs
            .windows(APPEND.len())
            .any(|bytes| bytes == APPEND.as_bytes())
    );
    assert!(
        recent
            .iter()
            .all(|row| row.name == "Bob" && row.action == "run" && row.folder.is_none())
    );
    let states: Vec<&str> = recent.iter().map(|row| row.state.as_str()).collect();
    assert_eq!(states, ["done", "done"]);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_nobody_answers_expires_and_the_tool_says_so() {
    let t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    let asked = spawn(&tools, t.run(&grant, APPEND));
    let card = t.card().await;
    t.studio.remote.sleep_through_ask(&card.id);
    // A late answer is not an answer, even before the timer notices.
    assert!(
        t.studio
            .remote
            .answer_work(&card.id, DeskAnswer::Always)
            .is_err()
    );
    assert!(
        asked
            .await
            .unwrap()
            .unwrap_err()
            .starts_with(WORK_UNANSWERED)
    );
    // Not answered counts as a no for the next minute: no card, no push.
    let soon = tools.call("use_desk", &t.run(&grant, APPEND)).await;
    assert!(soon.unwrap_err().starts_with(WORK_COOLING));
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    assert_eq!(t.studio.remote.desk_access().unwrap().always, []);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn always_allow_survives_a_restart_and_ends_when_removed() {
    let mut t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    let asked = spawn(&tools, t.run(&grant, APPEND));
    let card = t.card().await;
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Always)
        .unwrap();
    assert!(asked.await.unwrap().is_ok());
    // No card from now on, for a command or a file.
    assert!(tools.call("use_desk", &t.run(&grant, APPEND)).await.is_ok());
    let read = json!({"action":"read","desk":id(&t.studio),"grant":grant,"path":MARK});
    assert!(tools.call("use_desk", &read).await.unwrap().contains("xx"));
    assert_eq!(t.cards(), []);
    let always = t.studio.remote.desk_access().unwrap().always;
    assert_eq!(always.len(), 1);
    assert_eq!(
        (always[0].name.as_str(), always[0].persona_id.as_str()),
        ("Bob", "bob")
    );
    // The switch off keeps the row and stops it counting; on restores it.
    t.studio.remote.desk_work(Some(false)).unwrap();
    assert!(
        tools
            .call("use_desk", &t.run(&grant, APPEND))
            .await
            .is_err()
    );
    assert_eq!(t.studio.remote.desk_access().unwrap().always, always);
    t.studio.remote.desk_work(Some(true)).unwrap();
    assert!(tools.call("use_desk", &t.run(&grant, APPEND)).await.is_ok());
    assert_eq!(t.ran(), "xxx");
    // The desk restarts: the answer was written down, on this desk alone.
    assert!(t.studio.root.path().join("desk-work.json").exists());
    assert!(!t.home.root.path().join("desk-work.json").exists());
    let (host, peer) = (id(&t.studio), id(&t.home));
    let home = t.project.path().to_path_buf();
    t.studio = put_to_sleep(t.studio, &[&peer]).await.wake().await;
    t.studio.remote.set_work_home(&home);
    until("both desks are back", || {
        knows_on(&t.studio, &peer, "Bob") && knows_on(&t.home, &host, "Ada")
    })
    .await;
    assert_eq!(t.studio.remote.desk_access().unwrap().always, always);
    until("the computer is offered again", || {
        t.home.room.links().takes(&host, linked::DESK_WORK) == Some(true)
    })
    .await;
    assert!(tools.call("use_desk", &t.run(&grant, APPEND)).await.is_ok());
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "xxxx");
    // Remove ends it: the next ask raises a card again.
    t.studio.remote.revoke_project(&always[0].id).unwrap();
    assert_eq!(t.studio.remote.desk_access().unwrap().always, []);
    let asked = spawn(&tools, t.run(&grant, APPEND));
    let card = t.card().await;
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Deny)
        .unwrap();
    assert!(asked.await.unwrap().is_err());
    assert_eq!(t.ran(), "xxxx");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_admission_a_left_roster_or_a_removed_member_ends_always_allow() {
    let t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    assert!(
        answered(&t, &tools, &grant, DeskAnswer::Always)
            .await
            .is_ok()
    );
    assert_eq!(t.studio.remote.desk_access().unwrap().always.len(), 1);
    // The asking desk removed and added again holds a new admission: the
    // row saved under the old one is not listed and allows nothing.
    t.studio.remote.readmit_always();
    assert_eq!(t.studio.remote.desk_access().unwrap().always, []);
    assert!(
        answered(&t, &tools, &grant, DeskAnswer::Always)
            .await
            .is_ok()
    );
    assert_eq!(t.studio.remote.desk_access().unwrap().always.len(), 1);
    assert_eq!(t.ran(), "xx");
    // An archived teammate leaves its desk's roster: the row goes for
    // good, and nothing it sends is answered.
    t.home.room.cancel("bob").unwrap();
    t.home.room.archive("bob").await.unwrap();
    until("the row left with the teammate", || {
        t.studio.remote.desk_access().unwrap().always.is_empty()
    })
    .await;
    let links = t.home.room.links();
    let input: Input = serde_json::from_value(t.run(&grant, APPEND)).unwrap();
    let rpc = input.rpc(&Uuid::new_v4().to_string());
    let params = json!({"target":id(&t.studio),"teammate":"bob","turn":Uuid::new_v4().to_string(),"request":rpc});
    assert!(matches!(
        links.call(&id(&t.studio), "federation.mcp", params).await,
        Err(linked::CallError::Refused(_))
    ));
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "xx");
    t.home.room.restore("bob").await.unwrap();
    until("Bob is back on the roster", || {
        knows_on(&t.studio, &id(&t.home), "Bob")
    })
    .await;
    assert_eq!(t.studio.remote.desk_access().unwrap().always, []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_card_shows_all_that_allow_once_lets_run_and_a_long_command_is_refused() {
    let t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    fs::create_dir(t.project.path().join("inner")).unwrap();
    fs::write(t.project.path().join("notes.txt"), "one\ntwo\n").unwrap();
    // A command's directory.
    let mut run = t.run(&grant, "pwd");
    run["directory"] = json!("inner");
    let asked = spawn(&tools, run);
    let card = t.card().await;
    assert_eq!(
        (card.text.as_str(), card.directory.as_deref()),
        ("pwd", Some("inner"))
    );
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Once)
        .unwrap();
    let said: Value = serde_json::from_str(&asked.await.unwrap().unwrap()).unwrap();
    assert!(said["output"].as_str().unwrap().trim().ends_with("inner"));
    // An edit's path, what it takes out and what it puts in: what the card
    // showed is what changed.
    let edit = json!({"action":"edit","desk":id(&t.studio),"grant":grant,
        "path":"notes.txt","old_text":"two","new_text":"three"});
    let asked = spawn(&tools, edit);
    let card = t.card().await;
    assert_eq!(
        (
            card.action.as_str(),
            card.text.as_str(),
            card.removed.as_deref(),
            card.added.as_deref()
        ),
        ("edit", "notes.txt", Some("two"), Some("three"))
    );
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Once)
        .unwrap();
    assert!(asked.await.unwrap().is_ok());
    assert_eq!(
        fs::read_to_string(t.project.path().join("notes.txt")).unwrap(),
        "one\nthree\n"
    );
    // A search's pattern.
    let search = json!({"action":"search","desk":id(&t.studio),"grant":grant,
        "path":"","pattern":"three"});
    let asked = spawn(&tools, search);
    let card = t.card().await;
    assert_eq!(card.pattern.as_deref(), Some("three"));
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Deny)
        .unwrap();
    assert!(asked.await.unwrap().is_err());
    t.studio.remote.a_minute_later();
    // A command the person could not read whole on one card raises none.
    for long in [
        "true\n".repeat(21),
        format!("printf {}", "x".repeat(2048)),
        "printf a\u{1b}[2K".to_string(),
        "printf a\rprintf b".to_string(),
    ] {
        let refused = tools.call("use_desk", &t.run(&grant, &long)).await;
        assert!(refused.unwrap_err().starts_with(COMMAND_TOO_LONG));
    }
    assert_eq!(t.cards(), []);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paired_desktop_never_answers_always_or_its_own_teammates_ask() {
    let t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    let asked = spawn(&tools, t.run(&grant, APPEND));
    let card = t.card().await;
    let asking = linked::confirmed_record(t.studio.room.log(), &id(&t.home))
        .and_then(|record| record.key)
        .unwrap();
    let remote = &t.studio.remote;
    // No paired desktop makes the standing grant.
    for key in [Some("another-desktop"), Some(asking.as_str()), None] {
        assert!(
            remote
                .answer_work_as(&card.id, DeskAnswer::Always, Some(key))
                .is_err()
        );
    }
    // The asking desk's own pairing, or one with no key to tell, answers
    // nothing: not even a no.
    for answer in [DeskAnswer::Once, DeskAnswer::Deny] {
        assert!(
            remote
                .answer_work_as(&card.id, answer, Some(Some(&asking)))
                .is_err()
        );
        assert!(remote.answer_work_as(&card.id, answer, Some(None)).is_err());
    }
    assert_eq!(t.cards(), std::slice::from_ref(&card));
    assert_eq!(t.ran(), "");
    assert_eq!(remote.desk_access().unwrap().always, []);
    // A third desktop of the person's allows the one thing shown.
    remote
        .answer_work_as(&card.id, DeskAnswer::Once, Some(Some("another-desktop")))
        .unwrap();
    assert!(asked.await.unwrap().is_ok());
    assert_eq!(t.ran(), "x");
    assert_eq!(remote.desk_access().unwrap().always, []);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remove_wins_over_an_operation_always_allow_just_let_through() {
    let t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    assert!(
        answered(&t, &tools, &grant, DeskAnswer::Always)
            .await
            .is_ok()
    );
    assert_eq!(t.ran(), "x");
    let row = t.studio.remote.desk_access().unwrap().always[0].id.clone();
    // Remove lands after the row was read and before the command starts.
    let remote = t.studio.remote.clone();
    t.studio.remote.when_admitted(move || {
        let _ = remote.revoke_project(&row);
    });
    assert!(
        tools
            .call("use_desk", &t.run(&grant, APPEND))
            .await
            .is_err()
    );
    assert_eq!(t.ran(), "x");
    assert_eq!(t.studio.remote.desk_access().unwrap().always, []);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hotlines_own_files_are_not_read_or_changed_by_a_file_action() {
    let t = Trial::working().await;
    // The home folder holds this desk's data folder, as a real one does.
    let data = dunce::canonicalize(&t.studio.remote.root).unwrap();
    let home = data.parent().unwrap();
    t.studio.remote.set_work_home(home);
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    let inside = format!(
        "{}/desk-work.json",
        data.file_name().unwrap().to_str().unwrap()
    );
    let before = fs::read(data.join("desk-work.json")).unwrap();
    assert!(inside.ends_with("/desk-work.json") && !before.is_empty());
    for request in [
        json!({"action":"read","desk":id(&t.studio),"grant":grant,"path":inside}),
        json!({"action":"edit","desk":id(&t.studio),"grant":grant,"path":inside,
            "old_text":"true","new_text":"false"}),
    ] {
        let refused = tools.call("use_desk", &request).await;
        assert!(refused.unwrap_err().starts_with(WORK_OWN_FILES));
    }
    assert_eq!(t.cards(), []);
    assert_eq!(fs::read(data.join("desk-work.json")).unwrap(), before);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_teammate_that_leaves_its_roster_while_its_card_waits_is_told_it_left() {
    let t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    let asked = spawn(&tools, t.run(&grant, APPEND));
    let card = t.card().await;
    t.studio.remote.roster_without(&id(&t.home), "bob");
    assert!(asked.await.unwrap().unwrap_err().starts_with(WORK_LEFT));
    assert_eq!(t.cards(), []);
    assert!(
        t.studio
            .remote
            .answer_work(&card.id, DeskAnswer::Once)
            .is_err()
    );
    assert_eq!(t.ran(), "");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removing_the_asking_desk_from_the_space_ends_its_card_and_its_row() {
    let t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    let asked = spawn(&tools, t.run(&grant, APPEND));
    let card = t.card().await;
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Always)
        .unwrap();
    assert!(asked.await.unwrap().is_ok());
    let waiting = spawn(&tools, t.run(&grant, "sleep 30"));
    until("the command is running", || {
        !t.studio.remote.watch_access().borrow().is_empty()
    })
    .await;
    let (_, change) = t
        .studio
        .remote
        .remove_member(&desk_key(&t.home), false)
        .unwrap();
    t.studio.remote.members_changed(&change);
    assert!(waiting.await.unwrap().is_err());
    until("nothing is running", || {
        t.studio.remote.watch_access().borrow().is_empty()
    })
    .await;
    assert_eq!(t.studio.remote.desk_access().unwrap().always, []);
    assert!(
        tools
            .call("use_desk", &t.run(&grant, APPEND))
            .await
            .is_err()
    );
    assert_eq!(t.ran(), "x");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_a_linked_desk_sends_turns_the_switch_on_or_answers_its_own_card() {
    let t = Trial::new().await;
    t.studio.remote.set_work_home(t.project.path());
    let tools = t.begin().await;
    let links = t.home.room.links();
    let to = id(&t.studio);
    let refused = |cmd: &'static str, params: Value| {
        let (links, to) = (links.clone(), to.clone());
        async move {
            let answer = links.call(&to, cmd, params).await;
            assert!(
                matches!(answer, Err(linked::CallError::Refused(_))),
                "{cmd}"
            );
        }
    };
    refused("desks.work", json!({"allowed": true})).await;
    assert!(!t.studio.remote.desk_work(None).unwrap());
    assert!(!t.studio.root.path().join("desk-work.json").exists());
    t.studio.remote.desk_work(Some(true)).unwrap();
    let grant = t.computer(&tools).await.unwrap();
    let asked = spawn(&tools, t.run(&grant, APPEND));
    let card = t.card().await;
    for answer in ["once", "always"] {
        refused("desks.answer", json!({"ask": card.id, "answer": answer})).await;
    }
    refused("desks.revoke", json!({"grant": grant})).await;
    // Nor can a request carry an answer or a switch of its own.
    let input: Input = serde_json::from_value(t.run(&grant, APPEND)).unwrap();
    for (field, value) in [
        ("answer", json!("always")),
        ("allowed", json!(true)),
        ("always", json!(true)),
    ] {
        let mut rpc = input.rpc(&Uuid::new_v4().to_string());
        rpc["params"]["arguments"][field] = value;
        let params =
            json!({"target":to,"teammate":"bob","turn":Uuid::new_v4().to_string(),"request":rpc});
        refused("federation.mcp", params).await;
    }
    assert_eq!(t.cards(), std::slice::from_ref(&card));
    assert_eq!(t.ran(), "");
    assert_eq!(t.studio.remote.desk_access().unwrap().always, []);
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Deny)
        .unwrap();
    assert!(asked.await.unwrap().is_err());
    // A teammate that is not on the asking desk's roster raises no card.
    let rpc = input.rpc(&Uuid::new_v4().to_string());
    let params =
        json!({"target":to,"teammate":"mallory","turn":Uuid::new_v4().to_string(),"request":rpc});
    refused("federation.mcp", params).await;
    assert_eq!(t.cards(), []);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_saved_folder_grant_works_as_before_beside_the_switch() {
    let t = Trial::working().await;
    let folder = t.allow(DeskPolicy::Always, true);
    let tools = t.begin().await;
    let computer = t.computer(&tools).await.unwrap();
    assert_ne!(computer, folder.id);
    let listed = tools
        .call("use_desk", &json!({"action":"list"}))
        .await
        .unwrap();
    let listed: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed["desks"].as_array().unwrap().len(), 2);
    assert_eq!(listed["desks"][0]["grant"], folder.id);
    assert!(
        !listed["desks"][0]["actions"]
            .as_array()
            .unwrap()
            .contains(&json!("run"))
    );
    // The folder grant needs no card, and never runs a command.
    assert!(tools.call("use_desk", &t.edit(&folder)).await.is_ok());
    assert!(
        tools
            .call("use_desk", &t.run(&folder.id, APPEND))
            .await
            .is_err()
    );
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    // It is listed with its folder, and outlives the switch going off.
    let access = t.studio.remote.desk_access().unwrap();
    assert_eq!(access.grants, std::slice::from_ref(&folder));
    assert_eq!(
        access.recent[0].folder.as_deref(),
        Some(folder.folder.as_str())
    );
    // A folder grant's rows are as they were: no path is kept.
    assert_eq!(access.recent[0].text, None);
    t.studio.remote.desk_work(Some(false)).unwrap();
    assert!(
        tools
            .call("use_desk", &t.read(&folder))
            .await
            .unwrap()
            .contains(".padding(16)")
    );
    t.studio.remote.revoke_project(&folder.id).unwrap();
    assert!(tools.call("use_desk", &t.read(&folder)).await.is_err());
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_starts_in_the_home_folder_is_bounded_and_stops_with_the_switch() {
    let t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    let asked = spawn(&tools, t.run(&grant, "pwd"));
    let card = t.card().await;
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Always)
        .unwrap();
    let home = dunce::canonicalize(t.project.path()).unwrap();
    let said: Value = serde_json::from_str(&asked.await.unwrap().unwrap()).unwrap();
    assert_eq!(
        said["output"].as_str().unwrap().trim(),
        home.to_str().unwrap()
    );
    // A named directory, relative to the home folder or absolute.
    fs::create_dir(home.join("inner")).unwrap();
    for named in [
        "inner".to_string(),
        home.join("inner").display().to_string(),
    ] {
        let mut run = t.run(&grant, "pwd");
        run["directory"] = json!(named);
        let said: Value =
            serde_json::from_str(&tools.call("use_desk", &run).await.unwrap()).unwrap();
        assert!(said["output"].as_str().unwrap().trim().ends_with("inner"));
    }
    let mut nowhere = t.run(&grant, "pwd");
    nowhere["directory"] = json!("missing");
    assert!(tools.call("use_desk", &nowhere).await.is_err());
    // Only the end of a long output crosses, inside the same 64 KiB.
    let long = tools
        .call(
            "use_desk",
            &t.run(&grant, "head -c 200000 /dev/zero | tr '\\0' a; printf END"),
        )
        .await
        .unwrap();
    let long: Value = serde_json::from_str(&long).unwrap();
    let output = long["output"].as_str().unwrap();
    assert!(output.len() <= 64 * 1024 && output.ends_with("END"));
    assert!(output.starts_with("[The start of the output was left out.]"));
    // The command is handed a short list of variables, not this
    // process's own: cargo's are not among them.
    let env = tools
        .call(
            "use_desk",
            &t.run(
                &grant,
                "printf '%s %s' \"${CARGO_MANIFEST_DIR:-none}\" \"$TERM\"",
            ),
        )
        .await
        .unwrap();
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    let env: Value = serde_json::from_str(&env).unwrap();
    assert_eq!(env["output"], "none dumb");
    // A failing command is an answer, with its status.
    let failed = tools
        .call("use_desk", &t.run(&grant, "exit 3"))
        .await
        .unwrap();
    assert!(failed.contains("exit status 3"));
    // Turning the switch off ends a command that is still running.
    let slow = spawn(&tools, t.run(&grant, "sleep 30; printf late >> ran.txt"));
    until("the command is running", || {
        t.studio
            .remote
            .watch_access()
            .borrow()
            .iter()
            .any(|op| op.action == "run" && !op.pending)
    })
    .await;
    t.studio.remote.desk_work(Some(false)).unwrap();
    assert!(slow.await.unwrap().is_err());
    assert_eq!(t.studio.remote.watch_access().borrow().len(), 0);
    assert_eq!(t.ran(), "");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_desk_from_before_the_word_is_neither_offered_nor_sent_a_command() {
    let t = Trial::working().await;
    let tools = t.begin().await;
    let grant = t.computer(&tools).await.unwrap();
    let (host, peer) = (id(&t.studio), id(&t.home));
    // Studio hears Home as a desk that never said the word.
    t.studio.room.links().set_roster(
        &peer,
        t.studio.room.links().roster(&peer).unwrap(),
        vec![
            linked::DESK_MCP.into(),
            linked::COMMS.into(),
            linked::MEMBERS.into(),
        ],
        t.studio.room.links().theirs(&peer),
    );
    assert_eq!(t.computer(&tools).await, None);
    assert!(
        tools
            .call("use_desk", &t.run(&grant, APPEND))
            .await
            .is_err()
    );
    // Home hears Studio the same way, and sends it nothing.
    t.home.room.links().set_roster(
        &host,
        t.home.room.links().roster(&host).unwrap(),
        vec![
            linked::DESK_MCP.into(),
            linked::COMMS.into(),
            linked::MEMBERS.into(),
        ],
        t.home.room.links().theirs(&host),
    );
    assert!(
        tools
            .call("use_desk", &t.run(&grant, APPEND))
            .await
            .is_err()
    );
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    t.home.room.cancel("bob").unwrap();
}
