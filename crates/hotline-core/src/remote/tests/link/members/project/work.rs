//! "Teammates on other desks can work here", over a real sealed link: the
//! one setting, the card it raises on Ask every time, and its answers.
use super::*;
use crate::hands::{
    CHANGE_TOO_LONG, COMMAND_TOO_LONG, WORK_COOLING, WORK_DENIED, WORK_LEFT, WORK_OFF_SHOWN,
    WORK_OWN_FILES, WORK_UNANSWERED,
};

const MARK: &str = "ran.txt";
const APPEND: &str = "printf x >> ran.txt";
const SETTING: &str = "desk-work.json";
// A command runs in `sh` here and in `cmd` on Windows, where `;` separates
// nothing: `sleep 30; printf late` there is a `sleep` that fails at once, so
// a command meant to still be running had already ended. `&` runs one after
// the other in `cmd`, with the `sleep` and `printf` Git for Windows puts on
// PATH, as APPEND's `printf` already is.
/// Half a minute's wait, then a mark that must never be made.
#[cfg(not(windows))]
const SLOW: &str = "sleep 30; printf late >> ran.txt";
#[cfg(windows)]
const SLOW: &str = "sleep 30 & printf late >> ran.txt";
/// A second's wait, then a mark.
#[cfg(not(windows))]
const QUICK: &str = "sleep 1; printf z >> ran.txt";
#[cfg(windows)]
const QUICK: &str = "sleep 1 & printf z >> ran.txt";

impl Trial {
    fn run(&self, command: &str) -> Value {
        json!({"tool":"shell","desk":id(&self.studio),"command":command})
    }

    fn mode(&self) -> DeskMode {
        self.studio.remote.work_here(None).unwrap()
    }

    fn ran(&self) -> String {
        fs::read_to_string(self.project.path().join(MARK)).unwrap_or_default()
    }

    async fn running(&self) -> crate::contract::DeskOperation {
        let watch = self.studio.remote.watch_access();
        until("the command is running", || !watch.borrow().is_empty()).await;
        watch.borrow()[0].clone()
    }
}

fn spawn(tools: &TeammateTools, args: Value) -> tokio::task::JoinHandle<Result<String, String>> {
    let tools = tools.clone();
    tokio::spawn(async move { tools.desk(&args).await })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_desk_starts_on_ask_every_time_a_server_too() {
    let t = Trial::new().await;
    assert_eq!(t.mode(), DeskMode::Ask);
    assert_eq!(t.studio.remote.desk_access().unwrap().mode, DeskMode::Ask);
    // The default is not written down: nothing was chosen yet.
    assert!(!t.studio.root.path().join(SETTING).exists());
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    // Asking is all the default allows: nothing runs before an answer.
    let asked = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    assert_eq!(t.ran(), "");
    t.answer(&card.id, DeskAnswer::Deny).unwrap();
    assert!(asked.await.unwrap().is_err());
    assert_eq!(t.ran(), "");
    // A server starts the same, and takes every value: it is a desk like
    // any other, run from the person's other seats.
    let server = server("cleo", "Cleo").await;
    assert_eq!(server.remote.work_here(None), Ok(DeskMode::Ask));
    assert!(!server.root.path().join(SETTING).exists());
    for mode in [DeskMode::Always, DeskMode::Never, DeskMode::Ask] {
        assert_eq!(server.remote.work_here(Some(mode)), Ok(mode));
        assert_eq!(server.remote.work_here(None), Ok(mode));
    }
    // Bob's own desk is a server too, on Ask every time.
    assert_eq!(t.home.remote.work_here(None), Ok(DeskMode::Ask));
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn never_allow_refuses_in_one_sentence_and_the_desk_is_not_listed() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    t.allow(DeskMode::Never);
    assert!(!t.listed(&tools).await);
    for request in [t.run(APPEND), t.read(), t.edit()] {
        let refused = tools.desk(&request).await;
        assert!(refused.unwrap_err().starts_with(WORK_OFF_SHOWN));
    }
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    // Nothing refused this way is kept.
    assert_eq!(t.studio.remote.desk_access().unwrap().recent, []);
    // Choosing it while a card waits ends the card and runs nothing.
    t.allow(DeskMode::Ask);
    assert!(t.listed(&tools).await);
    let asked = spawn(&tools, t.run(APPEND));
    t.card().await;
    t.allow(DeskMode::Never);
    assert!(
        asked
            .await
            .unwrap()
            .unwrap_err()
            .starts_with(WORK_OFF_SHOWN)
    );
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ask_every_time_raises_one_card_a_teammate_and_allow_once_runs_only_what_it_showed() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let first = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    assert_eq!(
        (
            card.name.as_str(),
            card.action.as_str(),
            card.text.as_str(),
            card.more
        ),
        ("Bob", "shell", APPEND, 0)
    );
    assert_eq!(card.desk_id, id(&t.home));
    // A second ask waits behind the same card.
    let second = spawn(&tools, t.run("printf y >> ran.txt"));
    until("the second ask joined the card", || {
        t.cards().first().is_some_and(|card| card.more == 1)
    })
    .await;
    assert_eq!(t.cards().len(), 1);
    assert_eq!(t.cards()[0].id, card.id);
    assert_eq!(t.ran(), "");
    t.answer(&card.id, DeskAnswer::Once).unwrap();
    assert!(first.await.unwrap().is_ok());
    assert_eq!(t.ran(), "x");
    // The same answer cannot be given twice, and the next operation asks again.
    assert!(t.answer(&card.id, DeskAnswer::Once).is_err());
    let next = t.card().await;
    assert_ne!(next.id, card.id);
    assert_eq!((next.text.as_str(), next.more), ("printf y >> ran.txt", 0));
    assert_eq!(t.ran(), "x");
    t.answer(&next.id, DeskAnswer::Once).unwrap();
    assert!(second.await.unwrap().is_ok());
    assert_eq!(t.ran(), "xy");
    // Allow once is no setting: the next ask raises a card again.
    let third = spawn(&tools, t.run(APPEND));
    let again = t.card().await;
    assert_eq!(t.ran(), "xy");
    t.answer(&again.id, DeskAnswer::Once).unwrap();
    assert!(third.await.unwrap().is_ok());
    assert_eq!(t.ran(), "xyx");
    assert_eq!(t.mode(), DeskMode::Ask);
    assert!(!t.studio.root.path().join(SETTING).exists());
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn allowed_for_a_time_a_teammate_works_with_no_card_until_it_is_over_and_changes_no_setting()
{
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let first = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    let second = spawn(&tools, t.run(APPEND));
    until("the second ask joined the card", || {
        t.cards().first().is_some_and(|card| card.more == 1)
    })
    .await;
    // What waits runs, and so does the next with no card.
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Minutes15, "Ada's phone")
        .unwrap();
    assert!(first.await.unwrap().is_ok());
    assert!(second.await.unwrap().is_ok());
    assert!(tools.desk(&t.run(APPEND)).await.is_ok());
    assert_eq!((t.ran().as_str(), t.cards()), ("xxx", vec![]));
    assert_eq!(
        t.answer(&card.id, DeskAnswer::Once),
        Err("Ada's phone answered this already: Allow for 15 minutes.".to_owned())
    );
    // The setting is what it was, and says who may work until when.
    let work = t.studio.remote.desk_work(None, "Studio").unwrap();
    assert_eq!(work.mode, DeskMode::Ask);
    assert!(!t.studio.root.path().join(SETTING).exists());
    let [allowed] = work.allowed.as_slice() else {
        panic!("{:?}", work.allowed)
    };
    assert_eq!(
        (
            allowed.persona_id.as_str(),
            allowed.name.as_str(),
            allowed.by.as_str()
        ),
        ("bob", "Bob", "Ada's phone")
    );
    let left = allowed.until - crate::session::now_ms();
    assert!((14 * 60_000..=15 * 60_000).contains(&left), "{left}");
    // Over: a card again, and nothing listed.
    t.studio.remote.allowances_over();
    let asked = spawn(&tools, t.run(APPEND));
    let next = t.card().await;
    assert_eq!(t.ran(), "xxx");
    assert_eq!(
        t.studio.remote.desk_work(None, "Studio").unwrap().allowed,
        []
    );
    t.answer(&next.id, DeskAnswer::Deny).unwrap();
    assert!(asked.await.unwrap().is_err());
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_time_ended_early_stops_what_runs_and_a_new_setting_or_leaving_the_roster_ends_it() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let allow = async || {
        let asked = spawn(&tools, t.run(APPEND));
        t.answer(&t.card().await.id, DeskAnswer::Hours8).unwrap();
        assert!(asked.await.unwrap().is_ok());
    };
    let allowed = || t.studio.remote.desk_work(None, "Studio").unwrap().allowed;
    // Ended early: the command it has running stops, and the next asks.
    allow().await;
    let slow = spawn(&tools, t.run(SLOW));
    t.running().await;
    t.studio.remote.end_allowed("not-one", None).unwrap();
    assert_eq!(allowed().len(), 1);
    t.studio
        .remote
        .end_allowed(&allowed()[0].id.clone(), None)
        .unwrap();
    assert!(slow.await.unwrap().is_err());
    assert_eq!(allowed(), []);
    // Any change of the setting ends it, back to Ask every time included.
    allow().await;
    t.studio.remote.work_here(Some(DeskMode::Always)).unwrap();
    t.studio.remote.work_here(Some(DeskMode::Ask)).unwrap();
    assert_eq!(allowed(), []);
    // Ended between being let through and its start, it does not start.
    allow().await;
    let ran = t.ran();
    let remote = t.studio.remote.clone();
    t.studio.remote.when_admitted(move || {
        remote.allowances_over();
    });
    assert!(tools.desk(&t.run(APPEND)).await.is_err());
    assert_eq!(t.ran(), ran);
    t.studio.remote.when_admitted(|| {});
    // Gone from its desk's roster, it has no time left when it is back.
    allow().await;
    t.studio.remote.roster_without(&id(&t.home), "bob");
    assert_eq!(allowed(), []);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deny_refuses_what_waits_cools_for_a_minute_and_then_asks_again() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let first = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    let second = spawn(&tools, t.run("printf y >> ran.txt"));
    until("the second ask joined the card", || {
        t.cards().first().is_some_and(|card| card.more == 1)
    })
    .await;
    t.answer(&card.id, DeskAnswer::Deny).unwrap();
    for asked in [first, second] {
        assert!(asked.await.unwrap().unwrap_err().starts_with(WORK_DENIED));
    }
    assert_eq!(t.cards(), []);
    // For a minute after a Deny the same teammate raises no card.
    let soon = tools.desk(&t.run(APPEND)).await;
    assert!(soon.unwrap_err().starts_with(WORK_COOLING));
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    // An ask the person did not allow left no record at all.
    assert_eq!(t.studio.remote.desk_access().unwrap().recent, []);
    // Deny keeps no memory past that: a later ask raises a card again.
    t.studio.remote.a_minute_later();
    let third = spawn(&tools, t.run(APPEND));
    let again = t.card().await;
    assert_eq!(t.ran(), "");
    t.answer(&again.id, DeskAnswer::Once).unwrap();
    assert!(third.await.unwrap().is_ok());
    assert_eq!(t.ran(), "x");
    assert_eq!(t.mode(), DeskMode::Ask);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_nobody_answers_expires_says_so_and_cools_for_a_minute() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let asked = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    t.studio.remote.sleep_through_ask(&card.id);
    // A late answer is not an answer, even before the timer notices.
    for answer in [DeskAnswer::Always, DeskAnswer::Once] {
        assert!(t.answer(&card.id, answer).is_err());
    }
    assert!(
        asked
            .await
            .unwrap()
            .unwrap_err()
            .starts_with(WORK_UNANSWERED)
    );
    // Not answered counts as a no for the next minute: no card, no push.
    let soon = tools.desk(&t.run(APPEND)).await;
    assert!(soon.unwrap_err().starts_with(WORK_COOLING));
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    assert_eq!(t.mode(), DeskMode::Ask);
    t.studio.remote.a_minute_later();
    let later = spawn(&tools, t.run(APPEND));
    let fresh = t.card().await;
    assert_ne!(fresh.id, card.id);
    t.answer(&fresh.id, DeskAnswer::Deny).unwrap();
    assert!(later.await.unwrap().is_err());
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn always_allow_on_the_card_sets_the_setting_runs_what_waits_and_survives_a_restart() {
    let mut t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let first = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    let second = spawn(&tools, t.run(APPEND));
    until("the second ask joined the card", || {
        t.cards().first().is_some_and(|card| card.more == 1)
    })
    .await;
    t.answer(&card.id, DeskAnswer::Always).unwrap();
    // The card's third key is the setting, and everything waiting runs.
    assert_eq!(t.mode(), DeskMode::Always);
    for asked in [first, second] {
        assert!(asked.await.unwrap().is_ok());
    }
    assert_eq!(t.ran(), "xx");
    assert_eq!(t.cards(), []);
    // No card from now on, for a command or a file.
    assert!(tools.desk(&t.run(APPEND)).await.is_ok());
    let read = json!({"tool":"read","desk":id(&t.studio),"path":MARK});
    assert!(tools.desk(&read).await.unwrap().contains("xxx"));
    assert_eq!(t.cards(), []);
    // The desk restarts: the setting was written down, on this desk alone.
    let saved: Value =
        serde_json::from_slice(&fs::read(t.studio.root.path().join("desk-work.json")).unwrap())
            .unwrap();
    assert_eq!(saved["mode"], "always");
    assert!(saved["admission"].is_string());
    assert_eq!(saved["changes"][0]["new"], "always");
    assert!(!t.home.root.path().join(SETTING).exists());
    let (host, peer) = (id(&t.studio), id(&t.home));
    let home = t.project.path().to_path_buf();
    t.studio = put_to_sleep(t.studio, &[&peer]).await.wake().await;
    t.studio.remote.set_work_home(&home);
    until("both desks are back", || {
        knows_on(&t.studio, &peer, "Bob") && knows_on(&t.home, &host, "Ada")
    })
    .await;
    assert_eq!(t.mode(), DeskMode::Always);
    until("the computer is offered again", || {
        t.home.room.links().takes(&host, linked::DESK_WORK) == Some(true)
    })
    .await;
    assert!(tools.desk(&t.run(APPEND)).await.is_ok());
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "xxxx");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn always_allow_set_in_settings_raises_no_card_and_recent_says_what_ran() {
    let t = Trial::new().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    const INNER: &str = "cd inner && printf x >> ran.txt";
    fs::create_dir(t.project.path().join("inner")).unwrap();
    assert!(tools.desk(&t.run(INNER)).await.is_ok());
    assert!(tools.desk(&t.read()).await.unwrap().contains(".padding(8)"));
    assert_eq!(t.cards(), []);
    assert_eq!(
        fs::read_to_string(t.project.path().join("inner").join(MARK)).unwrap(),
        "x"
    );
    // Recent activity says what ran, where and by whom, newest first.
    let access = t.studio.remote.desk_access().unwrap();
    assert_eq!((access.mode, access.active.len()), (DeskMode::Always, 0));
    let rows: Vec<_> = access
        .recent
        .iter()
        .map(|row| {
            (
                row.name.as_str(),
                row.action.as_str(),
                row.text.as_deref(),
                row.directory.as_deref(),
                row.state.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Bob", "read", Some(FILE), None, "done"),
            ("Bob", "shell", Some(INNER), Some("~"), "done"),
        ]
    );
    // The asking desk's own journal has the ids and never the command.
    let theirs = std::fs::read(t.home.room.log().root().join("desk-operations.sqlite3")).unwrap();
    assert!(
        !theirs
            .windows(INNER.len())
            .any(|bytes| bytes == INNER.as_bytes())
    );
    // Back to Ask every time in Settings: the next operation raises a
    // card, and a read asks like anything else.
    t.allow(DeskMode::Ask);
    for request in [t.run(APPEND), t.read()] {
        let asked = spawn(&tools, request);
        let card = t.card().await;
        assert_eq!(t.ran(), "");
        t.answer(&card.id, DeskAnswer::Deny).unwrap();
        assert!(asked.await.unwrap().unwrap_err().starts_with(WORK_DENIED));
        t.studio.remote.a_minute_later();
    }
    assert_eq!(t.ran(), "");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_a_linked_desk_sends_changes_the_setting_or_answers_its_own_card() {
    let t = Trial::new().await;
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
    for mode in ["always", "ask", "never"] {
        refused("desks.work", json!({"mode": mode})).await;
    }
    refused("desks.work", json!({})).await;
    assert_eq!(t.mode(), DeskMode::Ask);
    assert!(!t.studio.root.path().join(SETTING).exists());
    assert!(t.listed(&tools).await);
    let asked = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    for answer in ["once", "always", "deny"] {
        refused("desks.answer", json!({"ask": card.id, "answer": answer})).await;
    }
    refused("desks.access", json!({})).await;
    // Nor can a request carry an answer or a setting of its own.
    let input = crate::hands::Call::new("shell", &json!({"command": APPEND})).unwrap();
    for (field, value) in [
        ("answer", json!("always")),
        ("mode", json!("always")),
        ("allowed", json!(true)),
        ("always", json!(true)),
    ] {
        let mut rpc = input.rpc(
            &Uuid::new_v4().to_string(),
            Some(crate::contract::Reach::Machine),
        );
        rpc["params"]["arguments"][field] = value;
        let params =
            json!({"target":to,"teammate":"bob","turn":Uuid::new_v4().to_string(),"request":rpc});
        refused("federation.mcp", params).await;
    }
    assert_eq!(t.cards(), std::slice::from_ref(&card));
    assert_eq!(t.ran(), "");
    assert_eq!(t.mode(), DeskMode::Ask);
    assert!(!t.studio.root.path().join(SETTING).exists());
    t.answer(&card.id, DeskAnswer::Deny).unwrap();
    assert!(asked.await.unwrap().is_err());
    // A teammate that is not on the asking desk's roster raises no card.
    let rpc = input.rpc(
        &Uuid::new_v4().to_string(),
        Some(crate::contract::Reach::Machine),
    );
    let params =
        json!({"target":to,"teammate":"mallory","turn":Uuid::new_v4().to_string(),"request":rpc});
    refused("federation.mcp", params).await;
    assert_eq!(t.cards(), []);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn any_seat_of_the_persons_answers_the_first_answer_wins_and_always_is_the_setting() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let answered = t.studio.remote.watch_answered();
    let asked = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    // The asking desk's own window answers like any other seat of the
    // person's: "Home" here is the desktop the asking teammate runs on.
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Once, "Home")
        .unwrap();
    assert!(asked.await.unwrap().is_ok());
    assert_eq!(t.ran(), "x");
    // A second answer, from the same seat or another, changes nothing and
    // says who answered first; the work ran once.
    for (answer, by) in [
        (DeskAnswer::Once, "Ada's phone"),
        (DeskAnswer::Always, "Ada's phone"),
        (DeskAnswer::Deny, "Home"),
    ] {
        assert_eq!(
            t.studio.remote.answer_work(&card.id, answer, by),
            Err("Home answered this already: Allow once.".to_owned())
        );
    }
    assert_eq!(t.ran(), "x");
    assert_eq!(t.mode(), DeskMode::Ask);
    let last = answered.borrow().last().cloned().unwrap();
    assert_eq!(
        (last.id.as_str(), last.answer, last.by.as_str()),
        (card.id.as_str(), DeskAnswer::Once, "Home")
    );
    assert_eq!(last.desk_id, id(&t.home));
    // Always allow from a seat away from the desk is the setting, recorded
    // under who chose it, and lets what waits run.
    let asked = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    t.studio
        .remote
        .answer_work(&card.id, DeskAnswer::Always, "Ada's phone")
        .unwrap();
    assert!(asked.await.unwrap().is_ok());
    assert_eq!(t.ran(), "xx");
    let setting = t.studio.remote.desk_work(None, "Studio").unwrap();
    assert_eq!(
        (setting.mode, setting.by.as_deref()),
        (DeskMode::Always, Some("Ada's phone"))
    );
    assert!(setting.at.is_some());
    assert_eq!(
        answered
            .borrow()
            .last()
            .map(|done| (done.answer, done.by.clone())),
        Some((DeskAnswer::Always, "Ada's phone".to_owned()))
    );
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_card_shows_all_that_allow_once_lets_run_and_a_long_command_is_refused() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    fs::create_dir(t.project.path().join("inner")).unwrap();
    fs::write(t.project.path().join("notes.txt"), "one\ntwo\n").unwrap();
    // A command, and the folder it starts in: the home folder.
    let asked = spawn(&tools, t.run("cd inner && pwd"));
    let card = t.card().await;
    assert_eq!(
        (
            card.action.as_str(),
            card.text.as_str(),
            card.directory.as_deref()
        ),
        ("shell", "cd inner && pwd", Some("~"))
    );
    t.studio
        .remote
        .answer_here(&card.id, DeskAnswer::Once)
        .unwrap();
    assert!(asked.await.unwrap().unwrap().trim().ends_with("inner"));
    // A new file's path and all of its text.
    let write = json!({"tool":"write","desk":id(&t.studio),"path":"inner/new.txt","content":"first\nsecond\n"});
    let asked = spawn(&tools, write);
    let card = t.card().await;
    assert_eq!(
        (
            card.action.as_str(),
            card.text.as_str(),
            card.removed.as_deref(),
            card.added.as_deref()
        ),
        ("write", "inner/new.txt", None, Some("first\nsecond\n"))
    );
    t.studio
        .remote
        .answer_here(&card.id, DeskAnswer::Once)
        .unwrap();
    assert!(asked.await.unwrap().is_ok());
    assert_eq!(
        fs::read_to_string(t.project.path().join("inner/new.txt")).unwrap(),
        "first\nsecond\n"
    );
    // A read, a listing and a find say the path, and the pattern.
    for (tool, args, action, text, pattern) in [
        (
            "read",
            json!({"path":"notes.txt"}),
            "read",
            "notes.txt",
            None,
        ),
        ("ls", json!({}), "ls", ".", None),
        ("ls", json!({"path":"inner"}), "ls", "inner", None),
        (
            "glob",
            json!({"pattern":"**/*.txt"}),
            "glob",
            ".",
            Some("**/*.txt"),
        ),
    ] {
        let mut call = args;
        call["tool"] = json!(tool);
        call["desk"] = json!(id(&t.studio));
        let asked = spawn(&tools, call);
        let card = t.card().await;
        assert_eq!(
            (
                card.action.as_str(),
                card.text.as_str(),
                card.pattern.as_deref()
            ),
            (action, text, pattern)
        );
        assert_eq!(
            (card.directory.as_deref(), card.added.as_deref()),
            (None, None)
        );
        t.studio
            .remote
            .answer_here(&card.id, DeskAnswer::Once)
            .unwrap();
        assert!(asked.await.unwrap().is_ok());
    }
    // An edit's path, what it takes out and what it puts in: what the card
    // showed is what changed.
    let edit = json!({"tool":"edit","desk":id(&t.studio),"path":"notes.txt","old_text":"two","new_text":"three"});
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
        .answer_here(&card.id, DeskAnswer::Once)
        .unwrap();
    assert!(asked.await.unwrap().is_ok());
    assert_eq!(
        fs::read_to_string(t.project.path().join("notes.txt")).unwrap(),
        "one\nthree\n"
    );
    // A search's pattern.
    let search = json!({"tool":"grep","desk":id(&t.studio),"path":"inner","pattern":"three"});
    let asked = spawn(&tools, search);
    let card = t.card().await;
    assert_eq!(
        (
            card.action.as_str(),
            card.text.as_str(),
            card.pattern.as_deref()
        ),
        ("grep", "inner", Some("three"))
    );
    t.studio
        .remote
        .answer_here(&card.id, DeskAnswer::Deny)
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
        let refused = tools.desk(&t.run(&long)).await;
        assert!(refused.unwrap_err().starts_with(COMMAND_TOO_LONG));
    }
    // Nor does a change too long to read.
    let big = json!({"tool":"write","desk":id(&t.studio),"path":"big.txt","content":"x".repeat(64 * 1024 + 1)});
    let refused = tools.desk(&big).await;
    assert!(refused.unwrap_err().starts_with(CHANGE_TOO_LONG));
    assert_eq!(t.cards(), []);
    assert!(!t.project.path().join("big.txt").exists());
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changing_the_setting_stops_what_was_let_through_but_not_started_and_never_ends_a_running_command()
 {
    let t = Trial::new().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    assert!(tools.desk(&t.run(APPEND)).await.is_ok());
    assert_eq!(t.ran(), "x");
    // The setting changes after an operation was let through and before
    // it starts. From Always allow to Ask every time: it does not run,
    // because nobody allowed it on a card.
    for mode in [DeskMode::Ask, DeskMode::Never] {
        t.allow(DeskMode::Always);
        let remote = t.studio.remote.clone();
        t.studio.remote.when_admitted(move || {
            remote.work_here(Some(mode)).unwrap();
        });
        assert!(tools.desk(&t.run(APPEND)).await.is_err());
        assert_eq!(t.mode(), mode);
        assert_eq!(t.ran(), "x");
        assert_eq!(t.cards(), []);
        assert_eq!(t.studio.remote.watch_access().borrow().len(), 0);
        t.studio.remote.when_admitted(|| {});
    }
    // One the person allowed on a card is stopped the same way by Never allow.
    t.allow(DeskMode::Ask);
    let asked = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    let remote = t.studio.remote.clone();
    t.studio.remote.when_admitted(move || {
        remote.work_here(Some(DeskMode::Never)).unwrap();
    });
    t.answer(&card.id, DeskAnswer::Once).unwrap();
    assert!(asked.await.unwrap().is_err());
    assert_eq!(t.ran(), "x");
    t.studio.remote.when_admitted(|| {});
    // Never allow ends a command that is already running, at once.
    t.allow(DeskMode::Always);
    let slow = spawn(&tools, t.run(SLOW));
    assert_eq!(t.running().await.action, "shell");
    let before = std::time::Instant::now();
    t.allow(DeskMode::Never);
    assert_eq!(t.studio.remote.watch_access().borrow().len(), 0);
    assert!(slow.await.unwrap().is_err());
    assert!(before.elapsed() < Duration::from_secs(10));
    assert_eq!(t.ran(), "x");
    // From Always allow to Ask every time leaves a running command to
    // finish, and the next one asks.
    t.allow(DeskMode::Always);
    let quick = spawn(&tools, t.run(QUICK));
    t.running().await;
    t.allow(DeskMode::Ask);
    let next = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    t.answer(&card.id, DeskAnswer::Deny).unwrap();
    assert!(next.await.unwrap().is_err());
    let _ = quick.await.unwrap();
    assert!(matches!(t.ran().as_str(), "x" | "xz"));
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_saved_folder_grant_is_not_honoured_and_its_file_is_left_untouched() {
    let t = Trial::new().await;
    // A grant as 0.53 saved it: this folder, for Bob, with no question asked.
    let old = Uuid::new_v4().to_string();
    let saved = json!([{
        "binding": {
            "space": "space", "root": "root", "local": "local", "admission": "admission",
            "key": desk_key(&t.home), "target": id(&t.studio),
        },
        "view": {
            "id": old, "deskId": id(&t.home), "personaId": "bob", "name": "Bob",
            "deskName": "Home", "folder": t.project.path(), "writable": true,
            "preview": false, "policy": "always",
        },
        "identity": "identity",
    }]);
    let file = t.studio.remote.root.join("desk-access.json");
    let before = serde_json::to_vec_pretty(&saved).unwrap();
    fs::write(&file, &before).unwrap();
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let listed = tools.desk(&json!({"tool":"list"})).await.unwrap();
    assert!(!listed.contains(&old));
    // Never allow refuses, though the old grant names Bob and the folder.
    t.allow(DeskMode::Never);
    assert!(!t.listed(&tools).await);
    for request in [t.read(), t.edit()] {
        let refused = tools.desk(&request).await;
        assert!(refused.unwrap_err().starts_with(WORK_OFF_SHOWN));
    }
    assert_eq!(fs::read(&file).unwrap(), before);
    // Ask every time: the old grant's "always" answers nothing. The person
    // is asked about the same read.
    t.allow(DeskMode::Ask);
    let asked = spawn(&tools, t.read());
    let card = t.card().await;
    t.answer(&card.id, DeskAnswer::Deny).unwrap();
    assert!(asked.await.unwrap().is_err());
    // A request in the old shape, carrying the old grant's id, is no request.
    t.allow(DeskMode::Always);
    for (name, arguments) in [
        ("read", json!({"grant": old, "path": FILE})),
        (
            "edit",
            json!({"grant": old, "path": FILE, "old_text": ".padding(8)", "new_text": ".padding(16)"}),
        ),
        ("ls", json!({"grant": old, "path": ""})),
        (
            "search",
            json!({"grant": old, "path": "", "pattern": "padding"}),
        ),
        ("run", json!({"grant": old, "command": APPEND})),
        (
            "status",
            json!({"grant": old, "operation": Uuid::new_v4().to_string()}),
        ),
        ("preview", json!({"grant": old, "path": FILE})),
    ] {
        let rpc = json!({"jsonrpc":"2.0","id":Uuid::new_v4().to_string(),"method":"tools/call","params":{"name":name,"arguments":arguments}});
        let params = json!({"target":id(&t.studio),"teammate":"bob","turn":Uuid::new_v4().to_string(),"request":rpc});
        let answer = t
            .home
            .room
            .links()
            .call(&id(&t.studio), "federation.mcp", params)
            .await;
        assert!(
            matches!(answer, Err(linked::CallError::Refused(_))),
            "{name}"
        );
    }
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(8)"
    );
    assert_eq!(fs::read(&file).unwrap(), before);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_teammate_that_leaves_its_roster_while_its_card_waits_is_told_it_left() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let asked = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    t.studio.remote.roster_without(&id(&t.home), "bob");
    assert!(asked.await.unwrap().unwrap_err().starts_with(WORK_LEFT));
    assert_eq!(t.cards(), []);
    assert!(
        t.studio
            .remote
            .answer_here(&card.id, DeskAnswer::Once)
            .is_err()
    );
    assert_eq!(t.ran(), "");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removing_the_asking_desk_from_the_space_ends_its_card_and_what_it_runs() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let running = spawn(&tools, t.run(SLOW));
    let card = t.card().await;
    t.answer(&card.id, DeskAnswer::Once).unwrap();
    t.running().await;
    let waiting = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    let (_, change) = t
        .studio
        .remote
        .remove_member(&desk_key(&t.home), false)
        .unwrap();
    t.studio.remote.members_changed(&change);
    assert!(running.await.unwrap().is_err());
    assert!(waiting.await.unwrap().is_err());
    until("nothing is running or waiting", || {
        t.studio.remote.watch_access().borrow().is_empty() && t.cards().is_empty()
    })
    .await;
    assert!(t.answer(&card.id, DeskAnswer::Always).is_err());
    assert_eq!(t.mode(), DeskMode::Ask);
    assert!(tools.desk(&t.run(APPEND)).await.is_err());
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hotlines_own_files_are_not_read_or_changed_by_a_file_action() {
    let t = Trial::new().await;
    t.allow(DeskMode::Always);
    // The home folder holds this desk's data folder, as a real one does.
    let data = dunce::canonicalize(&t.studio.remote.root).unwrap();
    let home = data.parent().unwrap();
    t.studio.remote.set_work_home(home);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let inside = format!("{}/{SETTING}", data.file_name().unwrap().to_str().unwrap());
    let before = fs::read(data.join(SETTING)).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&before).unwrap()["mode"],
        "always"
    );
    let folder = data.file_name().unwrap().to_str().unwrap();
    let absolute = data.join(SETTING).display().to_string();
    let requests = [
        json!({"tool":"read","desk":id(&t.studio),"path":inside}),
        json!({"tool":"read","desk":id(&t.studio),"path":absolute}),
        json!({"tool":"edit","desk":id(&t.studio),"path":inside,
            "old_text":"always","new_text":"never"}),
        json!({"tool":"write","desk":id(&t.studio),"path":inside,"content":"{\"mode\":\"always\"}"}),
        json!({"tool":"write","desk":id(&t.studio),"path":format!("{folder}/new.json"),"content":"{}"}),
        json!({"tool":"ls","desk":id(&t.studio),"path":folder}),
        json!({"tool":"grep","desk":id(&t.studio),"path":folder,"pattern":"mode"}),
        json!({"tool":"glob","desk":id(&t.studio),"path":folder,"pattern":"*.json"}),
    ];
    for request in &requests {
        let refused = tools.desk(request).await;
        assert!(refused.unwrap_err().starts_with(WORK_OWN_FILES));
    }
    assert_eq!(fs::read(data.join(SETTING)).unwrap(), before);
    // On Ask every time they are refused before a card is raised.
    t.studio.remote.work_here(Some(DeskMode::Ask)).unwrap();
    let before = fs::read(data.join(SETTING)).unwrap();
    for request in &requests {
        let refused = tools.desk(request).await.unwrap_err();
        assert!(refused.starts_with(WORK_OWN_FILES), "{refused}");
    }
    assert_eq!(t.cards(), []);
    assert_eq!(fs::read(data.join(SETTING)).unwrap(), before);
    assert_eq!(t.mode(), DeskMode::Ask);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_starts_in_the_home_folder_is_bounded_and_stops_when_the_person_stops_it() {
    let t = Trial::new().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let home = dunce::canonicalize(t.project.path()).unwrap();
    // `cmd`'s own `cd` says the folder as Windows spells it; Git's `pwd`
    // would say `/c/Users/...`.
    let pwd = if cfg!(windows) { "cd" } else { "pwd" };
    let said = tools.desk(&t.run(pwd)).await.unwrap();
    assert_eq!(said.trim(), home.to_str().unwrap());
    // Only the end of a long output crosses, inside the same 64 KiB.
    let long = if cfg!(windows) {
        "head -c 200000 /dev/zero | tr \\0 a & printf END"
    } else {
        "head -c 200000 /dev/zero | tr '\\0' a; printf END"
    };
    let output = tools.desk(&t.run(long)).await.unwrap();
    assert!(output.len() <= 64 * 1024 && output.ends_with("END"));
    assert!(output.starts_with("[The start of the output was left out.]"));
    // The command is handed a short list of variables, not this
    // process's own: cargo's are not among them.
    // `cmd` leaves an unset `%NAME%` as it was typed.
    let (probe, unset) = if cfg!(windows) {
        (
            "echo %CARGO_MANIFEST_DIR% %TERM%",
            "%CARGO_MANIFEST_DIR% dumb",
        )
    } else {
        (
            "printf '%s %s' \"${CARGO_MANIFEST_DIR:-none}\" \"$TERM\"",
            "none dumb",
        )
    };
    let env = tools.desk(&t.run(probe)).await.unwrap();
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    assert_eq!(env.trim_end(), unset);
    // Its own deadline is kept, as the desk's own shell keeps it.
    let mut timed = t.run("sleep 30");
    timed["timeout_seconds"] = json!(1);
    let late = tools.desk(&timed).await.unwrap_err();
    assert!(late.contains("did not finish within 1 seconds"), "{late}");
    // A failing command is an answer, with its status.
    let failed = tools.desk(&t.run("exit 3")).await.unwrap();
    assert!(failed.contains("exit status 3"));
    // Stop, on the desk, ends a command that is still running.
    let slow = spawn(&tools, t.run(SLOW));
    let running = t.running().await;
    assert_eq!(
        (running.action.as_str(), running.name.as_str()),
        ("shell", "Bob")
    );
    t.studio.remote.stop_project(&running.id).unwrap();
    assert!(slow.await.unwrap().is_err());
    until("nothing is running", || {
        t.studio.remote.watch_access().borrow().is_empty()
    })
    .await;
    assert_eq!(t.ran(), "");
    assert_eq!(t.mode(), DeskMode::Always);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_desk_from_before_the_word_is_neither_offered_nor_sent_a_command() {
    let t = Trial::new().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    // Studio's next roster would put back the words Home is made to miss
    // below.
    t.studio_has_said_all().await;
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
    let entry = t.entry(&tools).await;
    assert_eq!(entry["canWork"], false);
    assert!(
        entry["why"]
            .as_str()
            .unwrap()
            .starts_with("It does not let")
    );
    assert!(tools.desk(&t.run(APPEND)).await.is_err());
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
    assert_eq!(
        t.entry(&tools).await,
        json!({"name":t.studio_name(),"canWork":false,"why":"It needs a Hotline update."})
    );
    for request in [t.run(APPEND), t.read()] {
        assert!(tools.desk(&request).await.is_err());
    }
    assert_eq!(t.cards(), []);
    assert_eq!(t.ran(), "");
    t.home.room.cancel("bob").unwrap();
}

/// The seven tools, each called on Studio from Home and, with the same
/// arguments, by the function Studio's own loop calls: one answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_of_the_seven_tools_answers_across_the_link_as_the_desks_own_loop_would() {
    use crate::tools::{OutputTail, RunCommand, Workspace, call_file_tool};
    let t = Trial::new().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let home = dunce::canonicalize(t.project.path()).unwrap();
    fs::create_dir(home.join("src")).unwrap();
    fs::write(home.join("src/lib.rs"), "fn one() {}\nfn two() {}\n").unwrap();
    let local =
        Workspace::open(home.clone(), crate::contract::Reach::Machine, home.clone()).unwrap();
    let absolute = home.join("src/lib.rs").display().to_string();
    let table = [
        ("ls", json!({})),
        ("ls", json!({"path":"src"})),
        ("ls", json!({"path":"missing"})),
        ("read", json!({"path":"src/lib.rs"})),
        (
            "read",
            json!({"path":absolute,"start_line":2,"max_lines":1}),
        ),
        ("read", json!({"path":"missing.rs"})),
        ("grep", json!({"pattern":"fn \\w+","path":"src"})),
        (
            "grep",
            json!({"pattern":"two","literal":true,"glob":"**/*.rs","max_results":1}),
        ),
        ("grep", json!({"pattern":"("})),
        ("glob", json!({"pattern":"**/*.rs"})),
        ("glob", json!({"pattern":"*.swift","path":"."})),
        (
            "write",
            json!({"path":"src/new.rs","content":"fn three() {}\n"}),
        ),
        (
            "write",
            json!({"path":"src/new.rs","content":"again","overwrite":false}),
        ),
        (
            "edit",
            json!({"path":"src/lib.rs","old_text":"one","new_text":"uno"}),
        ),
        (
            "edit",
            json!({"path":"src/lib.rs","old_text":"fn","new_text":"pub fn"}),
        ),
        (
            "edit",
            json!({"path":"src/lib.rs","old_text":"fn","new_text":"pub fn","replace_all":true}),
        ),
        ("shell", json!({"command":"printf out; printf err >&2"})),
        ("shell", json!({"command":"cat src/lib.rs; exit 3"})),
    ];
    for (tool, args) in table {
        // A change is made twice, so the files are put back between.
        let before = fs::read(home.join("src/lib.rs")).unwrap();
        let had_new = home.join("src/new.rs").exists();
        let here = if tool == "shell" {
            RunCommand::new(local.clone())
                .with_plain_environment()
                .run(
                    serde_json::from_value(args.clone()).unwrap(),
                    CancellationToken::new(),
                    &OutputTail::default(),
                )
                .await
                .and_then(crate::tools::CommandOutcome::answer)
                .map(Value::from)
        } else {
            call_file_tool(&local, tool, args.clone()).await.unwrap()
        };
        let here = match here {
            Ok(Value::String(text)) => Ok(text),
            Ok(other) => Ok(other.to_string()),
            Err(error) => Err(error.to_string()),
        };
        fs::write(home.join("src/lib.rs"), before).unwrap();
        if !had_new {
            let _ = fs::remove_file(home.join("src/new.rs"));
        }
        let mut call = args.clone();
        call["tool"] = json!(tool);
        call["desk"] = json!(t.studio_name());
        let there = tools.desk(&call).await;
        assert_eq!(there, here, "{tool} {args}");
    }
    // Both the answers and the refusals were the tools' own.
    assert_eq!(
        fs::read_to_string(home.join("src/lib.rs")).unwrap(),
        "pub fn uno() {}\npub fn two() {}\n"
    );
    assert_eq!(
        fs::read_to_string(home.join("src/new.rs")).unwrap(),
        "fn three() {}\n"
    );
    assert_eq!(t.cards(), []);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_desktop_whose_window_is_closed_with_no_phone_is_listed_as_nobody_there_to_ask() {
    let mut t = Trial::new().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    t.close_window();
    let entry = t.entry(&tools).await;
    assert_eq!(entry["canWork"], false, "{entry}");
    assert!(
        entry["why"]
            .as_str()
            .unwrap()
            .starts_with("Nobody who could answer"),
        "{entry}"
    );
    // Always allow asks nobody, so the desk is listed again.
    t.allow(DeskMode::Always);
    assert!(t.listed(&tools).await);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn withdrawing_always_before_launch_blocks_the_entire_queue() {
    let t = Trial::new().await;
    let tools = t.begin().await;
    let one = spawn(&tools, t.run(APPEND));
    let card = t.card().await;
    let two = spawn(&tools, t.run(APPEND));
    until("two requests share a card", || {
        t.cards().first().is_some_and(|ask| ask.more == 1)
    })
    .await;
    let remote = t.studio.remote.clone();
    t.studio.remote.when_admitted(move || {
        remote.work_here(Some(DeskMode::Ask)).unwrap();
    });
    t.answer(&card.id, DeskAnswer::Always).unwrap();
    assert!(one.await.unwrap().is_err());
    assert!(two.await.unwrap().is_err());
    assert_eq!(t.ran(), "");
    t.studio.remote.when_admitted(|| {});
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn roster_loss_ends_a_running_command_without_a_waiting_card() {
    for mode in [DeskMode::Always, DeskMode::Ask] {
        let t = Trial::new().await;
        t.allow(mode);
        let tools = t.begin().await;
        let slow = spawn(&tools, t.run(SLOW));
        if mode == DeskMode::Ask {
            t.answer(&t.card().await.id, DeskAnswer::Once).unwrap();
        }
        t.running().await;
        assert_eq!(t.cards(), []);
        t.studio.remote.roster_without(&id(&t.home), "bob");
        assert_eq!(t.studio.remote.watch_access().borrow().len(), 0);
        assert!(
            tokio::time::timeout(Duration::from_secs(10), slow)
                .await
                .unwrap()
                .unwrap()
                .is_err()
        );
        assert_eq!(t.ran(), "");
        t.home.room.cancel("bob").unwrap();
    }
}

/// A desk that leaves its Space reads its setting again, an Always made
/// in that Space put back to Ask every time. A room that cannot say
/// whether this desk is still in its Space keeps refusing, and its setting
/// cannot be changed here until it can.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leaving_the_space_reads_the_setting_as_ask_and_an_unreadable_list_refuses() {
    let lone = desk("ada", "Ada").await;
    let space = crate::spaces::ensure(&lone.log).unwrap();
    lone.remote.found_members().unwrap();
    assert_eq!(
        lone.remote.work_here(Some(DeskMode::Always)),
        Ok(DeskMode::Always)
    );
    crate::spaces::leave(&lone.log, &space.id).unwrap();
    for _ in 0..2 {
        assert_eq!(lone.remote.work_here(None), Ok(DeskMode::Ask));
    }

    crate::spaces::ensure(&lone.log).unwrap();
    lone.remote.found_members().unwrap();
    assert_eq!(
        lone.remote.work_here(Some(DeskMode::Always)),
        Ok(DeskMode::Always)
    );
    // A crash in the middle of an append leaves the last line torn.
    let path = lone.root.path().join("room.jsonl");
    let whole = fs::metadata(&path).unwrap().len();
    let mut room = fs::OpenOptions::new().append(true).open(&path).unwrap();
    std::io::Write::write_all(&mut room, br#"{"kind":"setting","id":"to"#).unwrap();
    drop(room);
    // Nothing is read, and nothing can be changed here while the list
    // cannot say this desk is in it.
    assert!(lone.remote.work_here(None).is_err());
    assert!(lone.remote.work_here(Some(DeskMode::Never)).is_err());
    assert!(lone.remote.work_here(Some(DeskMode::Ask)).is_err());
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(whole)
        .unwrap();
    assert_eq!(lone.remote.work_here(None), Ok(DeskMode::Always));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn desktop_and_phone_owners_inspect_and_stop_work_on_a_headless_server_while_companion_and_link_cannot()
 {
    use crate::contract::{DeviceRole, PairKind};
    use crate::remote::{client, sealed};
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    async fn read_reply(socket: &mut client::Connection, id: i64) -> Value {
        loop {
            let Some(Ok(Message::Text(text))) = socket.next().await else {
                panic!("socket closed waiting for reply {id}");
            };
            let frame: Value = serde_json::from_str(&text).unwrap();
            if frame["id"] == id {
                return frame;
            }
        }
    }

    async fn send_cmd(socket: &mut client::Connection, id: i64, cmd: &str, params: Value) -> Value {
        socket
            .send(Message::text(
                json!({"id":id,"cmd":cmd,"params":params}).to_string(),
            ))
            .await
            .unwrap();
        read_reply(socket, id).await
    }

    async fn read_sub(socket: &mut client::Connection, id: i64) -> Value {
        socket
            .send(Message::text(
                json!({"id":id,"sub":{"view":"computerAccess"}}).to_string(),
            ))
            .await
            .unwrap();
        read_reply(socket, id).await
    }

    let (home, host, _, _, _) = super::super::fixture::pair().await;
    let home_key = home.remote.noise_keys().unwrap().0;
    let host_door = link_door(&host);

    // Pair a phone owner via the Space QR on `home`, then let `host` learn it.
    let space = crate::spaces::current(&home.log).unwrap();
    let qr = home.remote.space_phone(space.id, "local", vec![]).unwrap();
    let (phone_owner, _) = sealed::keypair().unwrap();
    let claim = json!({"secret":qr.payload.secret,"name":"Owner phone"});
    client::claim_as(&qr.payload, &phone_owner, &claim)
        .await
        .unwrap();
    let list = home.remote.list().unwrap();
    host.remote
        .join_members(list.root(), list.records())
        .unwrap();

    // Pair a companion phone directly with `host`.
    let companion_qr = host
        .remote
        .pairing_as(DeviceRole::Companion, Some(PairKind::Phone))
        .unwrap();
    let (companion, _) = sealed::keypair().unwrap();
    let companion_claim = json!({"secret":companion_qr.payload.secret,"name":"Companion"});
    client::claim_as(&companion_qr.payload, &companion, &companion_claim)
        .await
        .unwrap();

    // DesktopOwner and PhoneOwner can read desks.access, subscribe to
    // computerAccess, and invoke desks.stop (missing op, never forbidden).
    for (name, key) in [("DesktopOwner", &home_key), ("PhoneOwner", &phone_owner)] {
        let mut seat = client::open_as(&host_door, key).await.unwrap();
        let access = send_cmd(&mut seat, 1, "desks.access", json!({})).await;
        assert_eq!(access["ok"], true, "{name}: {access}");
        let sub = read_sub(&mut seat, 2).await;
        assert_eq!(sub["ok"], true, "{name}: {sub}");
        let stop = send_cmd(&mut seat, 3, "desks.stop", json!({"operation":"missing"})).await;
        assert_eq!(stop["ok"], false, "{name}: {stop}");
        assert_ne!(
            stop["code"], "forbidden",
            "{name} should not be forbidden from desks.stop: {stop}"
        );
    }

    // Companion phone is still refused.
    let mut seat = client::open_as(&host_door, &companion).await.unwrap();
    for (seq, cmd, params) in [
        (1, "desks.access", json!({})),
        (2, "desks.stop", json!({"operation":"missing"})),
    ] {
        let reply = send_cmd(&mut seat, seq, cmd, params).await;
        assert_eq!(reply["ok"], false, "companion {cmd}: {reply}");
        assert_eq!(reply["code"], "forbidden", "{reply}");
    }
    let sub = read_sub(&mut seat, 3).await;
    assert_eq!(sub["ok"], false, "companion sub: {sub}");
    assert_eq!(sub["code"], "forbidden", "{sub}");

    // Linked desk is still refused on both commands.
    let links = home.room.links();
    for (cmd, params) in [
        ("desks.access", json!({})),
        ("desks.stop", json!({"operation":"missing"})),
    ] {
        let answer = links.call(&id(&host), cmd, params).await;
        assert!(
            matches!(answer, Err(linked::CallError::Refused(_))),
            "link {cmd}: {answer:?}"
        );
    }
}
