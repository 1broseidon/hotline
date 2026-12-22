//! A teammate's Whole machine governs its work on another desk as it
//! governs Hotline Agent's loop: off, the desk being worked on keeps it in
//! a folder of its own there, with the walls of its own loop; on, it
//! reaches anywhere. The desk worked on applies it, from what the request
//! says, and a request that says nothing is walled.
use super::*;
use crate::contract::Reach;
use crate::hands::{WORK_NO_SHELL, WORK_OFF_SHOWN, WORK_UPDATE};

const SECRET: &str = "outside the folder";

impl Trial {
    /// Bob with Whole machine off.
    async fn walled() -> Self {
        let mut bob = persona("bob");
        bob.reach = Some(Reach::Workspace);
        Self::for_persona(bob).await
    }

    /// Bob's own folder on Studio.
    fn folder(&self) -> PathBuf {
        self.studio.remote.work_folder(&id(&self.home), "bob")
    }

    fn call(&self, tool: &str, args: Value) -> Value {
        let mut call = args;
        call["tool"] = json!(tool);
        call["desk"] = json!(id(&self.studio));
        call
    }

    /// A file outside Bob's folder, in Studio's home folder.
    fn outside(&self) -> PathBuf {
        let file = dunce::canonicalize(self.project.path())
            .unwrap()
            .join("outside.txt");
        fs::write(&file, SECRET).unwrap();
        file
    }

    /// A request with no reach in it, as a desk from before reach
    /// travelled sends one, straight over the link.
    async fn sent_without_reach(&self, call: &crate::hands::Call) -> Value {
        let id = Uuid::new_v4().to_string();
        let params = json!({"target":id_of(&self.studio),"teammate":"bob","turn":Uuid::new_v4().to_string(),"request":call.rpc(&id, None)});
        self.home
            .room
            .links()
            .call(&id_of(&self.studio), "federation.mcp", params)
            .await
            .unwrap()
    }
}

fn id_of(desk: &Linked) -> String {
    id(desk)
}

#[test]
fn each_teammate_on_another_desk_has_one_folder_of_its_own_beside_the_local_ones() {
    let root = tempfile::tempdir().unwrap();
    let folder = |desk: &str, who: &str| {
        crate::paths::default_workspace(root.path(), &crate::paths::qualified(desk, who))
    };
    let workspaces = crate::paths::workspaces_dir(root.path());
    let bob = folder("6d0f3c0e-1b8e-4f7a-9d55-8f1e0c4b2a10", "bob");
    // One plain name in the folder the local teammates' workspaces are in.
    assert_eq!(bob.parent(), Some(workspaces.as_path()));
    let name = bob.file_name().unwrap().to_str().unwrap();
    assert!(!name.contains('/') && !name.contains('\\') && name != ".." && name != ".");
    assert_eq!(name, "6d0f3c0e-1b8e-4f7a-9d55-8f1e0c4b2a10%2Fbob");
    // The same every time; another teammate, or the same name on another
    // desk, has another; and no local teammate's id names it.
    assert_eq!(bob, folder("6d0f3c0e-1b8e-4f7a-9d55-8f1e0c4b2a10", "bob"));
    assert_ne!(bob, folder("6d0f3c0e-1b8e-4f7a-9d55-8f1e0c4b2a10", "cleo"));
    assert_ne!(bob, folder("0b7d1e44-5f0a-4c2e-8a3b-1f9e6d2c7b55", "bob"));
    assert!(!crate::paths::valid_persona_id(name));
    assert_ne!(bob, crate::paths::default_workspace(root.path(), "bob"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_whole_machine_off_every_file_tool_stays_in_its_own_folder() {
    let t = Trial::walled().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let outside = t.outside();
    let folder = t.folder();
    // Nothing is made before the first operation runs.
    assert!(!folder.exists());
    let wrote = tools
        .desk(&t.call("write", json!({"path":"notes.txt","content":"inside"})))
        .await;
    assert!(wrote.is_ok(), "{wrote:?}");
    assert_eq!(
        fs::read_to_string(folder.join("notes.txt")).unwrap(),
        "inside"
    );
    assert_eq!(
        folder.parent(),
        Some(t.studio.root.path().join("workspaces").as_path())
    );
    // Studio's home folder is not where a relative path starts.
    assert!(!t.project.path().join("notes.txt").exists());
    let listed = tools.desk(&t.call("ls", json!({}))).await.unwrap();
    assert!(listed.contains("notes.txt"), "{listed}");
    assert!(!listed.contains(FILE), "{listed}");
    // A link out of the folder is not followed.
    std::os::unix::fs::symlink(&outside, folder.join("escape")).unwrap();
    let parent = outside.parent().unwrap().display().to_string();
    let up = Path::new("..").join("..").join("..").join("outside.txt");
    let paths = [
        outside.display().to_string(),
        up.display().to_string(),
        "escape".to_string(),
    ];
    for path in &paths {
        for request in [
            t.call("read", json!({"path": path})),
            t.call("write", json!({"path": path, "content": "changed"})),
            t.call(
                "edit",
                json!({"path": path, "old_text": SECRET, "new_text": "changed"}),
            ),
        ] {
            let answer = tools.desk(&request).await;
            assert!(answer.is_err(), "{request}: {answer:?}");
            assert!(!format!("{answer:?}").contains(SECRET), "{answer:?}");
        }
    }
    for request in [
        t.call("ls", json!({"path": parent})),
        t.call("ls", json!({"path": ".."})),
        t.call("grep", json!({"path": parent, "pattern": "outside"})),
        t.call("grep", json!({"path": "..", "pattern": "outside"})),
        t.call("glob", json!({"path": parent, "pattern": "*.txt"})),
        t.call("glob", json!({"path": "..", "pattern": "**/*.txt"})),
    ] {
        let answer = tools.desk(&request).await;
        assert!(
            answer.as_ref().is_err() || !answer.as_ref().unwrap().contains("outside.txt"),
            "{request}: {answer:?}"
        );
        assert!(!format!("{answer:?}").contains(SECRET), "{answer:?}");
    }
    // A search inside the folder does not follow the link out either.
    let found = tools
        .desk(&t.call("grep", json!({"pattern": "outside"})))
        .await;
    assert!(!format!("{found:?}").contains(SECRET), "{found:?}");
    assert_eq!(fs::read_to_string(&outside).unwrap(), SECRET);
    // Studio's own setting is in its data folder, which holds Bob's
    // folder: the wall keeps it out of reach all the same.
    let setting = t.studio.root.path().join(SETTING_FILE);
    let before = fs::read(&setting).unwrap();
    for path in [
        dunce::canonicalize(&setting).unwrap().display().to_string(),
        Path::new("..")
            .join("..")
            .join(SETTING_FILE)
            .display()
            .to_string(),
    ] {
        assert!(
            tools
                .desk(&t.call("read", json!({"path": path})))
                .await
                .is_err()
        );
        assert!(
            tools
                .desk(&t.call("write", json!({"path": path, "content": "{}"})))
                .await
                .is_err()
        );
    }
    assert_eq!(fs::read(&setting).unwrap(), before);
    t.home.room.cancel("bob").unwrap();
}

const SETTING_FILE: &str = "desk-work.json";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_whole_machine_off_a_command_runs_in_its_own_folder_in_the_confined_shell() {
    let t = Trial::walled().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    let outside = t.outside();
    let shell = |command: String| t.call("shell", json!({ "command": command }));
    if crate::tools::shell_available(Reach::Workspace).is_err() {
        // Where the desk's own loop offers no confined shell, neither does
        // this: the desk is still listed for the file tools, and a command
        // is refused before anything runs.
        let entry = t.entry(&tools).await;
        assert_eq!(entry["canWork"], true);
        assert!(entry["note"].as_str().unwrap().contains("desk_shell"));
        let refused = tools.desk(&shell("true".into())).await.unwrap_err();
        assert!(refused.starts_with(WORK_NO_SHELL), "{refused}");
        assert_eq!(t.studio.remote.desk_access().unwrap().recent, []);
        t.home.room.cancel("bob").unwrap();
        return;
    }
    assert_eq!(
        t.entry(&tools).await,
        json!({"name": t.studio_name(), "canWork": true})
    );
    let folder = dunce::canonicalize({
        tools
            .desk(&t.call("write", json!({"path":"a.txt","content":"a"})))
            .await
            .unwrap();
        t.folder()
    })
    .unwrap();
    let said = tools.desk(&shell("pwd".into())).await.unwrap();
    assert_eq!(said.trim(), folder.to_str().unwrap());
    let wrote = tools
        .desk(&shell("echo hi > made.txt".into()))
        .await
        .unwrap();
    assert!(!wrote.contains("[exit status"), "{wrote}");
    assert!(folder.join("made.txt").exists());
    // The same commands the local loop's own confinement test runs.
    std::os::unix::fs::symlink(&outside, folder.join("escape")).unwrap();
    let leak = outside.with_file_name("leak.txt");
    let beside = folder.parent().unwrap().join("beside.txt");
    // Bubblewrap gives the shell a /tmp of its own, writable scratch (the
    // local loop's test of synthetic parents keeps out of /tmp for this).
    // Studio's data folder is under the host's /tmp in a test on Linux, so
    // the folder beside Bob's is in that scratch there: the write succeeds
    // and is gone with the command. Anywhere else it is refused. Either
    // way the host never sees it, as checked below.
    let beside_in_scratch = cfg!(target_os = "linux") && folder.starts_with("/tmp");
    for (command, refused) in [
        (format!("cat {}", outside.display()), true),
        ("cat escape".to_string(), true),
        (format!("sh -c 'cat {}'", outside.display()), true),
        (format!("echo hi > {}", leak.display()), true),
        (
            format!("echo hi > {}", beside.display()),
            !beside_in_scratch,
        ),
    ] {
        let output = tools
            .desk(&shell(command.clone()))
            .await
            .unwrap_or_else(|e| e);
        if refused {
            assert!(output.contains("[exit status"), "{command}: {output}");
        }
        assert!(!output.contains(SECRET), "{command}: {output}");
    }
    assert!(!leak.exists());
    assert!(!beside.exists());
    assert_eq!(fs::read_to_string(&outside).unwrap(), SECRET);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_whole_machine_on_it_still_reaches_anywhere_and_never_blocks_both() {
    let t = Trial::new().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    let outside = t.outside();
    let read = tools
        .desk(&t.call("read", json!({"path": outside.display().to_string()})))
        .await
        .unwrap();
    assert!(read.contains(SECRET));
    let said = tools
        .desk(&t.call("shell", json!({"command": "pwd"})))
        .await
        .unwrap();
    assert_eq!(
        said.trim(),
        dunce::canonicalize(t.project.path())
            .unwrap()
            .to_str()
            .unwrap()
    );
    assert!(!t.folder().exists());
    let recent = t.studio.remote.desk_access().unwrap().recent;
    assert!(recent.iter().all(|row| row.reach == Reach::Machine));
    // Never allow refuses it, as it refuses a walled teammate below.
    t.allow(DeskMode::Never);
    for request in [
        t.call("read", json!({"path": outside.display().to_string()})),
        t.call("shell", json!({"command": "pwd"})),
    ] {
        assert!(
            tools
                .desk(&request)
                .await
                .unwrap_err()
                .starts_with(WORK_OFF_SHOWN)
        );
    }
    t.home.room.cancel("bob").unwrap();

    let t = Trial::walled().await;
    t.allow(DeskMode::Never);
    let tools = t.begin().await;
    assert!(!t.listed(&tools).await);
    for request in [
        t.call("write", json!({"path":"a.txt","content":"a"})),
        t.call("shell", json!({"command": "pwd"})),
    ] {
        assert!(
            tools
                .desk(&request)
                .await
                .unwrap_err()
                .starts_with(WORK_OFF_SHOWN)
        );
    }
    assert!(!t.folder().exists());
    assert_eq!(t.cards(), []);
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_card_and_recent_activity_say_its_own_folder_and_a_request_without_reach_is_walled() {
    let t = Trial::walled().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let asked = {
        let tools = tools.clone();
        let call = t.call("ls", json!({}));
        tokio::spawn(async move { tools.desk(&call).await })
    };
    let card = t.card().await;
    assert_eq!(card.reach, Reach::Workspace);
    // The card shows where a relative path starts: Bob's folder.
    let shown = card.directory.clone().unwrap();
    assert!(
        shown.ends_with(t.folder().file_name().unwrap().to_str().unwrap()),
        "{shown}"
    );
    assert_eq!(card.text, ".");
    t.answer(&card.id, DeskAnswer::Once).unwrap();
    assert!(asked.await.unwrap().is_ok());
    let recent = t.studio.remote.desk_access().unwrap().recent;
    assert_eq!(recent[0].reach, Reach::Workspace);
    assert_eq!(recent[0].directory.as_deref(), Some(shown.as_str()));
    // A desk from before reach travelled sends none: the call is walled.
    t.allow(DeskMode::Always);
    let outside = t.outside();
    let read =
        crate::hands::Call::new("read", &json!({"path": outside.display().to_string()})).unwrap();
    let answer = t.sent_without_reach(&read).await;
    let data = &answer["result"]["structuredContent"];
    assert!(data["error"].is_string(), "{answer}");
    assert!(!answer.to_string().contains(SECRET));
    let write = crate::hands::Call::new(
        "write",
        &json!({"path": "old-desk.txt", "content": "walled"}),
    )
    .unwrap();
    let answer = t.sent_without_reach(&write).await;
    assert!(
        !answer["result"]["structuredContent"]["output"].is_null(),
        "{answer}"
    );
    assert_eq!(
        fs::read_to_string(t.folder().join("old-desk.txt")).unwrap(),
        "walled"
    );
    assert!(!t.project.path().join("old-desk.txt").exists());
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_time_allowed_in_its_own_folder_lets_nothing_reach_past_it() {
    let t = Trial::walled().await;
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let ls = t.call("ls", json!({}));
    let asked = {
        let (tools, ls) = (tools.clone(), ls.clone());
        tokio::spawn(async move { tools.desk(&ls).await })
    };
    t.answer(&t.card().await.id, DeskAnswer::Day1).unwrap();
    assert!(asked.await.unwrap().is_ok());
    assert!(tools.desk(&ls).await.is_ok());
    assert_eq!(t.cards(), []);
    // The same teammate, now said to have Whole machine, is asked about.
    let call = crate::hands::Call::new("ls", &json!({})).unwrap();
    let rpc = call.rpc(&Uuid::new_v4().to_string(), Some(Reach::Machine));
    let params = json!({"target":id_of(&t.studio),"teammate":"bob","turn":Uuid::new_v4().to_string(),"request":rpc});
    let links = t.home.room.links();
    let studio = id_of(&t.studio);
    let wide = tokio::spawn(async move { links.call(&studio, "federation.mcp", params).await });
    let card = t.card().await;
    assert_eq!(card.reach, Reach::Machine);
    // Denied, it loses the time it had too.
    t.answer(&card.id, DeskAnswer::Deny).unwrap();
    assert!(!format!("{:?}", wide.await.unwrap()).contains("\"output\""));
    assert_eq!(
        t.studio.remote.desk_work(None, "Studio").unwrap().allowed,
        []
    );
    t.home.room.cancel("bob").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_desk_too_old_to_read_reach_is_sent_nothing_for_a_walled_teammate() {
    let t = Trial::walled().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    // Home hears Studio say every word but the one for reach.
    let links = t.home.room.links();
    let studio = id(&t.studio);
    let rows = links.roster(&studio).unwrap();
    let older: Vec<String> = linked::FEATURES
        .iter()
        .filter(|word| **word != linked::DESK_REACH)
        .map(ToString::to_string)
        .collect();
    links.set_roster(&studio, rows, older, Some(crate::contract::LinkSide::On));
    let entry = t.entry(&tools).await;
    assert_eq!(entry["canWork"], false);
    assert!(
        entry["why"].as_str().unwrap().contains("Hotline update"),
        "{entry}"
    );
    let refused = tools
        .desk(&t.call("write", json!({"path":"a.txt","content":"a"})))
        .await
        .unwrap_err();
    assert!(refused.starts_with(WORK_UPDATE), "{refused}");
    assert!(!t.folder().exists());
    assert!(!t.project.path().join("a.txt").exists());
    assert_eq!(t.studio.remote.desk_access().unwrap().recent, []);
    t.home.room.cancel("bob").unwrap();
}
