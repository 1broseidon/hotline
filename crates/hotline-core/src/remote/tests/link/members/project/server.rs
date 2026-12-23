//! A Hotline Server hosts a teammate's work as a desktop does (George,
//! 2026-12-15): the same setting, the same checks, the same tools. It has
//! no window, so its cards are offered to the person's other seats on it,
//! their phone and the window of any desktop of the Space, and the first
//! answer wins.
use super::*;
use crate::contract::Reach;
use crate::hands::{WORK_NOBODY, WORK_OFF_SHOWN, WORK_SERVER_UPDATE, WORK_UNANSWERED};

const MARK: &str = "ran.txt";
const APPEND: &str = "printf x >> ran.txt";

impl Trial {
    /// Bob on Home, a desktop, with Whole machine on, working on Cleo's
    /// server.
    async fn anywhere_on_server() -> Self {
        let mut bob = persona("bob");
        bob.reach = Some(Reach::Machine);
        Self::on_server(bob).await
    }

    fn on(&self, tool: &str, args: Value) -> Value {
        let mut call = args;
        call["tool"] = json!(tool);
        call["desk"] = json!(id(&self.studio));
        call
    }

    fn ran_on_server(&self) -> String {
        fs::read_to_string(self.project.path().join(MARK)).unwrap_or_default()
    }

    /// The cards waiting on the server, read without counting as a seat
    /// that could answer them.
    fn waiting_here(&self) -> Vec<DeskAsk> {
        self.studio.remote.watch_asks().borrow().clone()
    }

    async fn first_waiting(&self) -> DeskAsk {
        until("a card waits on the server", || {
            !self.waiting_here().is_empty()
        })
        .await;
        self.waiting_here().remove(0)
    }
}

fn spawn(tools: &TeammateTools, args: Value) -> tokio::task::JoinHandle<Result<String, String>> {
    let tools = tools.clone();
    tokio::spawn(async move { tools.desk(&args).await })
}

/// The card `sub` shows first, once one is there.
async fn card_on(seat: &mut OwnerSeat, sub: i64) -> Value {
    seat.until(sub, |cards| {
        cards.as_array().is_some_and(|cards| !cards.is_empty())
    })
    .await[0]
        .clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_hosts_each_tool_under_ask_with_the_owners_phone_answering() {
    exercise_all_tools(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_desktop_can_answer_for_all_seven_tools_on_a_server() {
    exercise_all_tools(true).await;
}

async fn exercise_all_tools(desktop: bool) {
    let t = Trial::anywhere_on_server().await;
    assert_eq!(t.studio.remote.work_here(None).unwrap(), DeskMode::Ask);
    let other = desk("ada", "Ada").await;
    linked_by(&t.home, &other).await;
    until("the server knows the second desktop", || {
        members_of(&t.studio) == keys(&[&t.studio, &t.home, &other])
    })
    .await;
    let mut owner = if desktop {
        OwnerSeat::window_of(&t.studio, &other).await
    } else {
        OwnerSeat::phone(&t.studio, &t.home, "Ada's phone", DeviceRole::Owner).await
    };
    let asks = owner.watch("deskAsks").await.unwrap();
    let tools = t.begin().await;
    assert_eq!(
        t.entry(&tools).await,
        json!({"name": t.studio_name(), "canWork": true})
    );
    let home = dunce::canonicalize(t.project.path()).unwrap();
    fs::create_dir(home.join("src")).unwrap();
    fs::write(home.join("src/lib.rs"), "fn one() {}\n").unwrap();
    let table = [
        ("ls", json!({"path":"src"}), "lib.rs"),
        ("read", json!({"path":"src/lib.rs"}), "fn one"),
        ("grep", json!({"pattern":"one","path":"src"}), "lib.rs"),
        ("glob", json!({"pattern":"**/*.rs"}), "lib.rs"),
        (
            "write",
            json!({"path":"src/new.rs","content":"fn two() {}\n"}),
            "",
        ),
        (
            "edit",
            json!({"path":"src/lib.rs","old_text":"one","new_text":"uno"}),
            "",
        ),
        ("shell", json!({"command":APPEND}), ""),
    ];
    for (tool, args, says) in table {
        let asked = spawn(&tools, t.on(tool, args));
        // The card reaches the owner, which answers it on the server.
        let card = card_on(&mut owner, asks).await;
        assert_eq!(card["action"], tool);
        assert_eq!(card["deskId"], id(&t.home));
        owner
            .command("desks.answer", json!({"ask": card["id"], "answer": "once"}))
            .await
            .unwrap();
        let answer = asked.await.unwrap().unwrap();
        assert!(answer.contains(says), "{tool}: {answer}");
        owner
            .until(asks, |cards| cards.as_array().is_some_and(Vec::is_empty))
            .await;
    }
    assert_eq!(
        fs::read_to_string(home.join("src/lib.rs")).unwrap(),
        "fn uno() {}\n"
    );
    assert!(home.join("src/new.rs").exists());
    assert_eq!(t.ran_on_server(), "x");
    // What ran is recorded on the server, and the owner reads it there.
    let page = owner.command("desks.activity", json!({})).await.unwrap();
    let rows = page["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 7);
    assert_eq!(rows[0]["action"], "shell");
    assert_eq!(rows[0]["text"], APPEND);
    assert_eq!(page["more"], false);
    owner.close();
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_nobody_of_the_persons_connected_the_ask_waits_for_one_then_says_who_was_missing() {
    let t = Trial::anywhere_on_server().await;
    let tools = t.begin().await;
    // No window, no phone: desk_list says so, and why.
    let entry = t.entry(&tools).await;
    assert_eq!(entry["canWork"], false, "{entry}");
    assert!(
        entry["why"]
            .as_str()
            .unwrap()
            .starts_with("Nobody who could answer its ask is connected to it now"),
        "{entry}"
    );
    // Asked anyway, the card waits for a seat to appear, and one that
    // connects within its five minutes sees it and answers it.
    let asked = spawn(&tools, t.on("shell", json!({"command": APPEND})));
    let waiting = t.first_waiting().await;
    let mut phone = OwnerSeat::phone(&t.studio, &t.home, "Ada's phone", DeviceRole::Owner).await;
    let asks = phone.watch("deskAsks").await.unwrap();
    let card = card_on(&mut phone, asks).await;
    assert_eq!(card["id"], waiting.id);
    phone
        .command("desks.answer", json!({"ask": waiting.id, "answer": "once"}))
        .await
        .unwrap();
    assert!(asked.await.unwrap().is_ok());
    assert_eq!(t.ran_on_server(), "x");
    // With the phone's app closed again, a card nobody saw runs out and
    // the teammate reads that nobody was there to answer it.
    phone.close();
    until("the phone's seat is gone", || {
        t.studio.remote.who_answers() == "nobody"
    })
    .await;
    t.studio.remote.a_minute_later();
    let asked = spawn(&tools, t.on("shell", json!({"command": APPEND})));
    let waiting = t.first_waiting().await;
    t.studio.remote.sleep_through_ask(&waiting.id);
    let refused = asked.await.unwrap().unwrap_err();
    assert!(refused.starts_with(WORK_NOBODY), "{refused}");
    assert_eq!(t.ran_on_server(), "x");
    // A phone that gets the server's notifications is someone to ask: the
    // desk is listed, with a note that the ask goes to the phone.
    t.studio.remote.a_minute_later();
    let mut notified =
        OwnerSeat::phone(&t.studio, &t.home, "Ada's other phone", DeviceRole::Owner).await;
    notified
        .command(
            "mobile.push_register",
            json!({"token": "ExponentPushToken[test]", "platform": "ios"}),
        )
        .await
        .unwrap();
    notified.close();
    until("only the notification is left", || {
        t.studio.remote.who_answers() == "push"
    })
    .await;
    let entry = t.entry(&tools).await;
    assert_eq!(entry["canWork"], true, "{entry}");
    assert!(
        entry["note"]
            .as_str()
            .unwrap()
            .contains("goes to their phone"),
        "{entry}"
    );
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_answer_wins_across_a_phone_and_a_desktops_window() {
    let t = Trial::anywhere_on_server().await;
    let mut phone = OwnerSeat::phone(&t.studio, &t.home, "Ada's phone", DeviceRole::Owner).await;
    // The window of Home, the very desktop Bob runs on, is one of the
    // person's seats on the server like any other.
    let mut window = OwnerSeat::window_of(&t.studio, &t.home).await;
    let phone_asks = phone.watch("deskAsks").await.unwrap();
    let phone_answers = phone.watch("deskAnswers").await.unwrap();
    let window_asks = window.watch("deskAsks").await.unwrap();
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let asked = spawn(&tools, t.on("shell", json!({"command": APPEND})));
    let on_phone = card_on(&mut phone, phone_asks).await;
    let on_window = card_on(&mut window, window_asks).await;
    assert_eq!(on_phone["id"], on_window["id"]);
    window
        .command(
            "desks.answer",
            json!({"ask": on_window["id"], "answer": "once"}),
        )
        .await
        .unwrap();
    // The phone's answer comes second: refused, saying who answered.
    let late = phone
        .command(
            "desks.answer",
            json!({"ask": on_phone["id"], "answer": "always"}),
        )
        .await
        .unwrap_err();
    let home_name = linked::confirmed_record(t.studio.room.log(), &id(&t.home))
        .unwrap()
        .shown();
    assert!(
        late.starts_with(&home_name) && late.ends_with(" answered this already: Allow once."),
        "{late}"
    );
    assert!(asked.await.unwrap().is_ok());
    assert_eq!(t.ran_on_server(), "x");
    assert_eq!(t.studio.remote.work_here(None).unwrap(), DeskMode::Ask);
    // The phone, still showing the card, reads who answered it.
    let answered = phone
        .until(phone_answers, |done| {
            done.as_array().is_some_and(|done| !done.is_empty())
        })
        .await;
    assert_eq!(answered[0]["id"], on_phone["id"]);
    assert_eq!(answered[0]["answer"], "once");
    assert!(answered[0]["by"].as_str().unwrap().starts_with(&home_name));
    // Pressed again on either, nothing runs twice.
    for seat in [&mut phone, &mut window] {
        assert!(
            seat.command(
                "desks.answer",
                json!({"ask": on_phone["id"], "answer": "once"})
            )
            .await
            .is_err()
        );
    }
    assert_eq!(t.ran_on_server(), "x");
    phone.close();
    window.close();
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_a_companion_and_a_teammate_never_answer_set_or_read_a_servers_work() {
    let t = Trial::anywhere_on_server().await;
    let mut phone = OwnerSeat::phone(&t.studio, &t.home, "Ada's phone", DeviceRole::Owner).await;
    phone.watch("deskAsks").await.unwrap();
    let mut companion = OwnerSeat::phone(
        &t.studio,
        &t.home,
        "A friend's phone",
        DeviceRole::Companion,
    )
    .await;
    let tools = t.begin().await;
    let asked = spawn(&tools, t.on("shell", json!({"command": APPEND})));
    let card = t.first_waiting().await;
    // The asking desk's link carries no answer and no setting.
    let links = t.home.room.links();
    let server = id(&t.studio);
    for (cmd, params) in [
        ("desks.answer", json!({"ask": card.id, "answer": "always"})),
        ("desks.answer", json!({"ask": card.id, "answer": "once"})),
        ("desks.work", json!({"mode": "always"})),
        ("desks.work", json!({"end": "x"})),
        ("desks.work", json!({})),
        ("desks.activity", json!({})),
    ] {
        assert!(
            matches!(
                links.call(&server, cmd, params).await,
                Err(linked::CallError::Refused(_))
            ),
            "{cmd}"
        );
    }
    // An owner pairing without a signed admission has no work controls either.
    let mut unsigned = OwnerSeat::paired(&t.studio, None, "Unlisted", DeviceRole::Owner).await;
    for (cmd, params) in [
        ("desks.answer", json!({"ask": card.id, "answer": "once"})),
        ("desks.work", json!({"mode": "always"})),
        ("desks.work", json!({"end": "x"})),
        ("desks.work", json!({})),
        ("desks.activity", json!({})),
    ] {
        assert!(
            unsigned.command(cmd, params.clone()).await.is_err(),
            "{cmd}"
        );
        assert!(companion.command(cmd, params).await.is_err(), "{cmd}");
    }
    for view in ["deskAsks", "deskAnswers"] {
        assert!(unsigned.watch(view).await.is_err(), "{view}");
        assert!(companion.watch(view).await.is_err(), "{view}");
    }
    // The teammate's own tools carry no answer either: an argument that
    // tries is refused before any card.
    let sneaky = tools
        .desk(&t.on("shell", json!({"command": APPEND, "answer": "always"})))
        .await;
    assert!(sneaky.is_err());
    assert_eq!(t.waiting_here().len(), 1);
    assert_eq!(t.studio.remote.work_here(None).unwrap(), DeskMode::Ask);
    assert_eq!(t.ran_on_server(), "");
    phone
        .command("desks.answer", json!({"ask": card.id, "answer": "deny"}))
        .await
        .unwrap();
    assert!(asked.await.unwrap().is_err());
    assert_eq!(t.ran_on_server(), "");
    phone.close();
    unsigned.close();
    companion.close();
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_owners_desktop_sets_a_servers_setting_from_its_window_and_it_survives_a_restart() {
    let mut t = Trial::anywhere_on_server().await;
    let mut window = OwnerSeat::window_of(&t.studio, &t.home).await;
    let read = window.command("desks.work", json!({})).await.unwrap();
    assert_eq!(read["mode"], "ask");
    assert_eq!(read["scope"]["server"], true);
    assert_ne!(read["scope"]["account"].as_str().unwrap(), "");
    let set = window
        .command("desks.work", json!({"mode": "always"}))
        .await
        .unwrap();
    let home_name = linked::confirmed_record(t.studio.room.log(), &id(&t.home))
        .unwrap()
        .shown();
    assert_eq!(set["mode"], "always");
    assert!(set["by"].as_str().unwrap().starts_with(&home_name));
    assert!(set["at"].is_i64());
    // The server keeps it, in its own file, as a desktop does.
    let saved: Value =
        serde_json::from_slice(&fs::read(t.studio.root.path().join("desk-work.json")).unwrap())
            .unwrap();
    assert_eq!(saved["mode"], "always");
    assert!(saved["admission"].is_string());
    assert_eq!(saved["changes"][0]["new"], "always");
    window.close();
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    assert!(
        tools
            .desk(&t.on("shell", json!({"command": APPEND})))
            .await
            .is_ok()
    );
    assert_eq!(t.ran_on_server(), "x");
    // The server restarts: the setting and who chose it stand.
    let (host, peer) = (id(&t.studio), id(&t.home));
    let home = t.project.path().to_path_buf();
    t.studio = put_to_sleep(t.studio, &[&peer]).await.wake().await;
    t.studio.remote.set_work_home(&home);
    until("both desks are back", || {
        knows_on(&t.studio, &peer, "Bob") && knows_on(&t.home, &host, "Cleo")
    })
    .await;
    let after = t.studio.remote.desk_work(None, "unused").unwrap();
    assert_eq!(
        (after.mode, after.by.as_deref()),
        (DeskMode::Always, set["by"].as_str())
    );
    until("the server is offered again", || {
        t.home.room.links().takes(&host, linked::DESK_HOST) == Some(true)
    })
    .await;
    assert!(
        tools
            .desk(&t.on("shell", json!({"command": APPEND})))
            .await
            .is_ok()
    );
    assert_eq!(t.ran_on_server(), "xx");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn never_allow_on_a_server_refuses_with_its_reason() {
    let t = Trial::anywhere_on_server().await;
    let mut phone = OwnerSeat::phone(&t.studio, &t.home, "Ada's phone", DeviceRole::Owner).await;
    phone
        .command("desks.work", json!({"mode": "never"}))
        .await
        .unwrap();
    let tools = t.begin().await;
    assert_eq!(
        t.entry(&tools).await,
        json!({"name": t.studio_name(), "canWork": false, "why": "It does not let teammates on other desks work there. The person can change that in Settings › Space, on that desk's row (Teammates on other desks can work here), from any desktop of the Space or from their phone."})
    );
    let refused = tools
        .desk(&t.on("shell", json!({"command": APPEND})))
        .await
        .unwrap_err();
    assert!(refused.starts_with(WORK_OFF_SHOWN), "{refused}");
    assert_eq!(t.waiting_here().len(), 0);
    assert_eq!(t.ran_on_server(), "");
    phone.close();
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_whole_machine_off_a_teammate_stays_in_its_own_folder_on_a_server() {
    let mut bob = persona("bob");
    bob.reach = Some(Reach::Workspace);
    let t = Trial::on_server(bob).await;
    let mut phone = OwnerSeat::phone(&t.studio, &t.home, "Ada's phone", DeviceRole::Owner).await;
    phone
        .command("desks.work", json!({"mode": "always"}))
        .await
        .unwrap();
    phone.close();
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let folder = t.studio.remote.work_folder(&id(&t.home), "bob");
    let outside = dunce::canonicalize(t.project.path())
        .unwrap()
        .join("outside.txt");
    fs::write(&outside, "the server's own").unwrap();
    // Inside its folder, in the server's data folder beside its own
    // teammates' workspaces.
    tools
        .desk(&t.on("write", json!({"path": "mine.txt", "content": "walled"})))
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(folder.join("mine.txt")).unwrap(),
        "walled"
    );
    assert!(
        dunce::canonicalize(&folder)
            .unwrap()
            .starts_with(dunce::canonicalize(t.studio.root.path()).unwrap())
    );
    // Out of it, by an absolute path or `..`, nothing is read or changed.
    let absolute = outside.display().to_string();
    for call in [
        t.on("read", json!({"path": absolute})),
        t.on("write", json!({"path": absolute, "content": "x"})),
        t.on("read", json!({"path": "../../outside.txt"})),
    ] {
        assert!(tools.desk(&call).await.is_err(), "{call}");
    }
    assert_eq!(fs::read_to_string(&outside).unwrap(), "the server's own");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recent_activity_on_a_server_is_read_by_the_persons_seats_a_page_at_a_time() {
    let t = Trial::anywhere_on_server().await;
    let mut window = OwnerSeat::window_of(&t.studio, &t.home).await;
    window
        .command("desks.work", json!({"mode": "always"}))
        .await
        .unwrap();
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    for _ in 0..23 {
        tools.desk(&t.on("ls", json!({}))).await.unwrap();
    }
    let first = window.command("desks.activity", json!({})).await.unwrap();
    let rows = first["rows"].as_array().unwrap();
    assert_eq!((rows.len(), &first["more"]), (20, &json!(true)));
    assert!(
        rows.iter()
            .all(|row| row["name"] == "Bob" && row["text"] == ".")
    );
    let last = rows.last().unwrap();
    let second = window
        .command(
            "desks.activity",
            json!({"before": {"at": last["at"], "id": last["id"]}}),
        )
        .await
        .unwrap();
    let older = second["rows"].as_array().unwrap();
    assert_eq!((older.len(), &second["more"]), (3, &json!(false)));
    // An older row keeps its tool and outcome, not what ran.
    assert!(
        older
            .iter()
            .all(|row| row["action"] == "ls" && row["text"].is_null())
    );
    let ids: std::collections::BTreeSet<_> = rows
        .iter()
        .chain(older)
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), 23);
    window.close();
    // A companion and the link read none of it.
    let mut companion = OwnerSeat::phone(
        &t.studio,
        &t.home,
        "A friend's phone",
        DeviceRole::Companion,
    )
    .await;
    assert!(
        companion
            .command("desks.activity", json!({}))
            .await
            .is_err()
    );
    companion.close();
    assert!(matches!(
        t.home
            .room
            .links()
            .call(&id(&t.studio), "desks.activity", json!({}))
            .await,
        Err(linked::CallError::Refused(_))
    ));
    t.home.room.cancel("bob").unwrap();
}

/// Older rows that no binding of now shows make no older page: the page
/// says there is more only once a row it would show is found.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recent_activity_says_there_is_more_only_for_a_row_it_would_show() {
    use crate::hands::journal::{Journal, Record};
    let t = Trial::anywhere_on_server().await;
    let journal = Journal::open(t.studio.root.path()).unwrap();
    for n in 0..5 {
        journal
            .reserve(&Record {
                id: &format!("elsewhere-{n}"),
                grant: "a binding that is gone",
                peer: "a desk that left",
                teammate: "bob",
                turn: "turn",
                action: "ls",
                incoming: true,
            })
            .unwrap();
    }
    assert_eq!(
        t.studio.remote.work_here(Some(DeskMode::Always)),
        Ok(DeskMode::Always)
    );
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    for _ in 0..20 {
        tools.desk(&t.on("ls", json!({}))).await.unwrap();
    }
    let first = t.studio.remote.desk_activity(None).unwrap();
    assert_eq!((first.rows.len(), first.more), (20, false));
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_too_old_to_host_is_named_and_sent_nothing_and_an_older_asker_hears_the_old_sentence()
 {
    let t = Trial::anywhere_on_server().await;
    let tools = t.begin().await;
    // Studio is a current server: the words faked below hold only once it
    // has nothing new to say.
    t.studio_has_said_all().await;
    // Home hears the server say every word but the new one: a server
    // from before servers hosted work.
    let links = t.home.room.links();
    let server = id(&t.studio);
    let rows = links.roster(&server).unwrap();
    let older = |without: &str| -> Vec<String> {
        linked::FEATURES
            .iter()
            .filter(|word| **word != without)
            .map(ToString::to_string)
            .collect()
    };
    links.set_roster(
        &server,
        rows.clone(),
        older(linked::DESK_HOST),
        Some(crate::contract::LinkSide::On),
    );
    let entry = t.entry(&tools).await;
    assert_eq!(
        entry,
        json!({"name": t.studio_name(), "canWork": false, "why": "It is a Hotline Server too old to host teammates' work. It needs a Hotline update."})
    );
    let refused = tools
        .desk(&t.on("shell", json!({"command": APPEND})))
        .await
        .unwrap_err();
    assert!(refused.starts_with(WORK_SERVER_UPDATE), "{refused}");
    assert_eq!(t.waiting_here().len(), 0);
    links.set_roster(
        &server,
        rows,
        older(""),
        Some(crate::contract::LinkSide::On),
    );
    // The server hears Home say every word but the new one: an asking
    // desk from before it. A card nobody saw ends in the sentence that
    // desk knows.
    let asked = spawn(&tools, t.on("shell", json!({"command": APPEND})));
    let waiting = t.first_waiting().await;
    let home = id(&t.home);
    let theirs = t.studio.room.links();
    let rows = theirs.roster(&home).unwrap();
    theirs.set_roster(
        &home,
        rows,
        older(linked::DESK_HOST),
        Some(crate::contract::LinkSide::On),
    );
    t.studio.remote.sleep_through_ask(&waiting.id);
    let refused = asked.await.unwrap().unwrap_err();
    assert!(refused.starts_with(WORK_UNANSWERED), "{refused}");
    assert_eq!(t.ran_on_server(), "");
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn simultaneous_answers_consume_one_card_and_only_the_winner_can_set_always() {
    let t = Trial::anywhere_on_server().await;
    let mut phone = OwnerSeat::phone(&t.studio, &t.home, "Phone", DeviceRole::Owner).await;
    let mut window = OwnerSeat::window_of(&t.studio, &t.home).await;
    let tools = t.begin().await;
    let asked = spawn(&tools, t.on("shell", json!({"command": APPEND})));
    let card = t.first_waiting().await;
    let (once, always) = tokio::join!(
        phone.command("desks.answer", json!({"ask":card.id,"answer":"once"})),
        window.command("desks.answer", json!({"ask":card.id,"answer":"always"}))
    );
    assert_ne!(once.is_ok(), always.is_ok());
    assert!(asked.await.unwrap().is_ok());
    assert_eq!(t.ran_on_server(), "x");
    assert_eq!(
        t.studio.remote.work_here(None).unwrap(),
        if always.is_ok() {
            DeskMode::Always
        } else {
            DeskMode::Ask
        }
    );
    phone.close();
    window.close();
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_readmitted_phone_must_reconnect_before_it_can_see_or_change_work() {
    let t = Trial::anywhere_on_server().await;
    let mut phone = OwnerSeat::phone(&t.studio, &t.home, "Phone", DeviceRole::Owner).await;
    phone.command("desks.work", json!({})).await.unwrap();
    let asks = phone.watch("deskAsks").await.unwrap();
    phone
        .until(asks, |cards| cards.as_array().is_some_and(Vec::is_empty))
        .await;
    let device = t
        .studio
        .remote
        .devices()
        .into_iter()
        .find(|d| d.name == "Phone")
        .unwrap();
    // Deliberately keep the old socket alive across both list updates.
    t.home
        .remote
        .remove_member(device.public_key.as_deref().unwrap(), false)
        .unwrap();
    t.studio.remote.merge_members(records_of(&t.home)).unwrap();
    assert!(phone.command("desks.activity", json!({})).await.is_err());
    t.home.remote.admit_space_phone_member(&device).unwrap();
    t.studio.remote.merge_members(records_of(&t.home)).unwrap();
    for view in ["deskAsks", "deskAnswers"] {
        assert!(phone.watch(view).await.is_err());
    }
    assert!(
        phone
            .command("desks.work", json!({"mode":"always"}))
            .await
            .is_err()
    );
    assert_eq!(t.studio.remote.work_here(None).unwrap(), DeskMode::Ask);
    // A previously open subscription must close before the next card.
    let tools = t.begin().await;
    let asked = spawn(&tools, t.on("shell", json!({"command": APPEND})));
    let card = t.first_waiting().await;
    until("the old stream is closed", || phone.serving.is_finished()).await;
    assert_eq!(t.ran_on_server(), "");
    t.studio.remote.sleep_through_ask(&card.id);
    assert!(asked.await.unwrap().is_err());
    t.home.room.cancel("bob").unwrap();
    phone.close();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversion_tie_needs_the_members_own_proof_to_authorize_work() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let t = Trial::anywhere_on_server().await;
    let member = desk_key(&t.home);
    let window = {
        let mut state = lock(&t.studio.remote.state);
        let grant = state
            .saved
            .grants
            .iter_mut()
            .find(|g| g.member.as_ref() == Some(&member))
            .unwrap();
        grant.work_proof = None;
        grant.device.public_key.clone().unwrap()
    };
    let key = URL_SAFE_NO_PAD.decode(&window).unwrap();
    let opening = || t.studio.remote.authenticate_v2(&key).unwrap();
    let unproven = opening();
    assert!(!unproven.owns_work());
    t.studio.remote.tie_window(&member, &window).unwrap();
    assert!(!unproven.owns_work());
    assert!(opening().owns_work());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_admission_cannot_commit_an_in_flight_decision_or_receive_work_pushes() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let t = Trial::anywhere_on_server().await;
    let mut unsigned = OwnerSeat::paired(&t.studio, None, "Unlisted", DeviceRole::Owner).await;
    unsigned
        .command(
            "mobile.push_register",
            json!({"token":"ExponentPushToken[no]","platform":"ios"}),
        )
        .await
        .unwrap();
    assert_eq!(t.studio.remote.who_answers(), "nobody");
    let mut phone = OwnerSeat::phone(&t.studio, &t.home, "Phone", DeviceRole::Owner).await;
    phone
        .command(
            "mobile.push_register",
            json!({"token":"ExponentPushToken[yes]","platform":"ios"}),
        )
        .await
        .unwrap();
    let device = t
        .studio
        .remote
        .devices()
        .into_iter()
        .find(|d| d.name == "Phone")
        .unwrap();
    let key = device.public_key.as_deref().unwrap();
    let seat = t
        .studio
        .remote
        .authenticate_v2(&URL_SAFE_NO_PAD.decode(key).unwrap())
        .unwrap();
    assert!(seat.owns_work());
    assert_eq!(t.studio.remote.work_phones(), ["ExponentPushToken[yes]"]);
    let tools = t.begin().await;
    let asked = spawn(&tools, t.on("shell", json!({"command": APPEND})));
    let card = t.first_waiting().await;
    t.home.remote.remove_member(key, false).unwrap();
    // Both signed records reach the target in a single merge.
    t.home.remote.admit_space_phone_member(&device).unwrap();
    let change = t.studio.remote.merge_members(records_of(&t.home)).unwrap();
    if change.stored {
        assert!(change.removed.iter().any(|k| k == key));
        t.studio.remote.members_changed(&change);
    }
    assert!(!seat.owns_work());
    assert!(
        t.studio
            .remote
            .desk_work_as(Some(DeskMode::Always), "stale", Some(&seat))
            .is_err()
    );
    assert!(
        t.studio
            .remote
            .answer_work_as(&card.id, DeskAnswer::Always, "stale", Some(&seat))
            .is_err()
    );
    assert!(t.studio.remote.end_allowed("x", Some(&seat)).is_err());
    assert_eq!(t.studio.remote.work_here(None).unwrap(), DeskMode::Ask);
    assert_eq!(t.studio.remote.work_phones().len(), 0);
    t.studio.remote.sleep_through_ask(&card.id);
    assert!(asked.await.unwrap().is_err());
    assert_eq!(t.ran_on_server(), "");
    unsigned.close();
    phone.close();
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_owner_sets_tags_on_a_second_desk_and_reads_them_after_restart() {
    let mut t = Trial::anywhere_on_server().await;
    let mut owner = OwnerSeat::window_of(&t.studio, &t.home).await;
    let mut unlisted = OwnerSeat::paired(&t.studio, None, "Unlisted", DeviceRole::Owner).await;
    let computers = json!({"change":{"tag":"computers","enabled":true}});
    let off = json!({"change":{"tag":"teammates","enabled":false}});
    assert!(unlisted.command("desks.tags", json!({})).await.is_err());
    assert!(
        unlisted
            .command("desks.tags", computers.clone())
            .await
            .is_err()
    );
    assert_eq!(
        owner.command("desks.tags", json!({})).await.unwrap()["teammates"],
        true
    );
    assert!(
        owner
            .command("desks.tags", off.clone())
            .await
            .unwrap_err()
            .contains("archive")
    );
    assert_eq!(
        owner.command("desks.tags", computers).await.unwrap()["computers"],
        true
    );
    assert!(t.studio.remote.space_computers().await.unwrap().offering);
    t.studio.room.archive("cleo").await.unwrap();
    assert_eq!(
        owner.command("desks.tags", off).await.unwrap()["teammates"],
        false
    );
    assert!(t.studio.room.restore("cleo").await.is_err());
    owner.close();
    unlisted.close();
    let peer = id(&t.home);
    t.studio = put_to_sleep(t.studio, &[&peer]).await.wake_server().await;
    let mut next = OwnerSeat::window_of(&t.studio, &t.home).await;
    let tags = next.command("desks.tags", json!({})).await.unwrap();
    assert_eq!(tags["teammates"], false);
    assert_eq!(tags["computers"], true);
    next.command(
        "desks.tags",
        json!({"change":{"tag":"teammates","enabled":true}}),
    )
    .await
    .unwrap();
    t.studio.room.restore("cleo").await.unwrap();
    next.close();
}
