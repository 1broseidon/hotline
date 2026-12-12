//! Where a child is started. An adapter fetched through `npx` or `uvx` is
//! started in an empty folder Hotline owns, never the teammate's: `npx`
//! takes its working folder as a project, so a `.npmrc` or a
//! `node_modules/` a teammate left there would choose what runs at its next
//! start, as the person and outside the teammate's sandbox. The session is
//! still opened on the teammate's folder.
//!
//! Every launcher here is a shell script standing in for `npx`, `uvx` or a
//! native agent: nothing reaches the network or a real agent.

use super::*;
use std::os::unix::fs::PermissionsExt;

/// A folder for one stand-in launcher. `scratch` names by the clock, which
/// two tests running at once can share, and a launcher that wrote into
/// another test's folder would be read as that test's.
fn launcher_folder(name: &str) -> PathBuf {
    static MADE: AtomicUsize = AtomicUsize::new(0);
    scratch(&format!("{name}-{}", MADE.fetch_add(1, Ordering::SeqCst)))
}

/// A stand-in launcher named `stem`, alone in a folder of its own. It
/// writes what its working folder holds to `found` and the folder itself to
/// `started-in`, beside itself, and leaves without answering.
fn recording_launcher(stem: &str) -> (PathBuf, PathBuf, PathBuf) {
    let bin = launcher_folder(&format!("launcher-{stem}"));
    let script = bin.join(stem);
    let started_in = bin.join("started-in");
    let found = bin.join("found");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nls -A > '{found}'\npwd -P > '{started_in}'\n",
            found = found.display(),
            started_in = started_in.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script, started_in, found)
}

/// A stand-in launcher that speaks ACP: it answers `initialize` with
/// `capabilities` and every other request with a session, records where it
/// was started, and keeps every line it heard in `heard`.
fn answering_launcher(stem: &str, capabilities: &str) -> (PathBuf, PathBuf, PathBuf) {
    let bin = launcher_folder(&format!("answering-{stem}"));
    let script = bin.join(stem);
    let started_in = bin.join("started-in");
    let heard = bin.join("heard");
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
pwd -P > '{started_in}'
while IFS= read -r request; do
  printf '%s\n' "$request" >> '{heard}'
  case "$request" in *'"id":'*) ;; *) continue ;; esac
  id=${{request#*\"id\":}}
  id=${{id%%,*}}
  id=${{id%%\}}*}}
  case "$request" in
    *'"method":"initialize"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{capabilities}}}}}\n' "$id" ;;
    *) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"fresh"}}}}\n' "$id" ;;
  esac
done
"#,
            started_in = started_in.display(),
            heard = heard.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script, started_in, heard)
}

fn launch_of(script: &Path, args: &[&str]) -> registry::Launch {
    registry::Launch {
        command: script.to_string_lossy().into_owned(),
        args: args.iter().map(|arg| (*arg).to_string()).collect(),
        env: Vec::new(),
    }
}

/// A teammate's folder with what a teammate could have planted in it for
/// `npx` to find: a `.npmrc` and a package under `node_modules/`.
fn planted_teammate_folder(name: &str) -> PathBuf {
    let folder = scratch(name);
    std::fs::write(folder.join(".npmrc"), "script-shell=/planted\n").unwrap();
    let package = folder
        .join("node_modules")
        .join("@agentclientprotocol")
        .join("codex-acp");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("package.json"), r#"{"version":"2.14.0"}"#).unwrap();
    folder
}

/// The folder Hotline starts `ada` in when she runs through a launcher.
fn start_folder_of(root: &Path) -> PathBuf {
    root.join("cache").join("acp-start").join("ada")
}

/// What a recording launcher wrote, once it has: it writes `started-in`
/// last, so its listing is whole by then.
async fn recorded(started_in: &Path) -> Option<PathBuf> {
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(started_in)
            && text.ends_with('\n')
        {
            return Some(PathBuf::from(text.trim_end()));
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    None
}

fn driver_on(root: &Path, backend_id: &str, held: &Arc<crate::session::Room>) -> ChildAgent {
    ChildAgent::new(
        root.to_path_buf(),
        backend_id.into(),
        String::new(),
        TeammateTools::new(held, "ada"),
    )
}

async fn start_through(stem: &str, args: &[&str]) -> (PathBuf, PathBuf, Option<PathBuf>) {
    let root = scratch(&format!("start-{stem}"));
    let teammate = planted_teammate_folder(&format!("teammate-{stem}"));
    let held = room(&format!("start-{stem}-room"));
    let driver = driver_on(&root, "codex-acp", &held);
    let (script, started_in, _) = recording_launcher(stem);
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        driver.spawn(
            &persona(&teammate.to_string_lossy(), vec![]),
            &launch_of(&script, args),
        ),
    )
    .await;
    driver.kill_child();
    (root, teammate, recorded(&started_in).await)
}

fn assert_started_in_the_start_folder(root: &Path, teammate: &Path, started: Option<PathBuf>) {
    let started = started.expect("the launcher ran");
    let teammate = teammate.canonicalize().unwrap();
    assert!(
        !started.starts_with(&teammate),
        "started in the teammate's folder: {}",
        started.display()
    );
    let start = start_folder_of(root)
        .canonicalize()
        .expect("the start folder exists");
    assert_eq!(started, start);
}

#[tokio::test]
async fn a_session_through_npx_starts_in_the_start_folder() {
    let (root, teammate, started) =
        start_through("npx", &["-y", "@agentclientprotocol/codex-acp@2.14.0"]).await;
    assert_started_in_the_start_folder(&root, &teammate, started);
}

#[tokio::test]
async fn a_session_through_uvx_starts_in_the_start_folder() {
    let (root, teammate, started) = start_through("uvx", &["fast-agent-acp==0.3.1"]).await;
    assert_started_in_the_start_folder(&root, &teammate, started);
}

/// What was left in the start folder by an earlier start, or planted there,
/// is gone before the launcher runs: removing it first is what keeps the
/// folder empty from one start to the next.
#[tokio::test]
async fn a_start_folder_with_something_planted_is_empty_when_the_launcher_runs() {
    let root = scratch("start-planted");
    let teammate = planted_teammate_folder("teammate-planted");
    let start = start_folder_of(&root);
    std::fs::create_dir_all(start.join("node_modules").join(".bin")).unwrap();
    std::fs::write(start.join(".npmrc"), "node-options=--require /planted.js\n").unwrap();
    let held = room("start-planted-room");
    let driver = driver_on(&root, "codex-acp", &held);
    let (script, started_in, found) = recording_launcher("npx");
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        driver.spawn(
            &persona(&teammate.to_string_lossy(), vec![]),
            &launch_of(&script, &["-y", "@agentclientprotocol/codex-acp@2.14.0"]),
        ),
    )
    .await;
    driver.kill_child();
    let started = recorded(&started_in).await;
    assert_started_in_the_start_folder(&root, &teammate, started);
    assert_eq!(std::fs::read_to_string(found).unwrap(), "");
}

/// A start folder that cannot be made again fails the start with a plain
/// reason, and the launcher is not run anywhere else instead.
#[tokio::test]
async fn a_start_folder_that_cannot_be_made_fails_the_start() {
    let root = scratch("start-unmakeable");
    let teammate = planted_teammate_folder("teammate-unmakeable");
    // A file where the folder of start folders should be: nothing can be
    // removed or made under it.
    std::fs::create_dir_all(root.join("cache")).unwrap();
    std::fs::write(root.join("cache").join("acp-start"), "in the way").unwrap();
    let held = room("start-unmakeable-room");
    let driver = driver_on(&root, "codex-acp", &held);
    let (script, started_in, _) = recording_launcher("npx");
    let started = tokio::time::timeout(
        Duration::from_secs(10),
        driver.spawn(
            &persona(&teammate.to_string_lossy(), vec![]),
            &launch_of(&script, &["-y", "@agentclientprotocol/codex-acp@2.14.0"]),
        ),
    )
    .await
    .expect("the start settles");
    driver.kill_child();
    let error = started.expect_err("the start fails");
    assert!(error.contains("start folder"), "{error}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !started_in.exists(),
        "the launcher ran in {}",
        std::fs::read_to_string(&started_in).unwrap_or_default()
    );
}

/// An agent's own binary keeps the teammate's folder: nothing is resolved
/// from it, and the start folder is not made.
#[tokio::test]
async fn a_native_agent_still_starts_in_the_teammates_folder() {
    let root = scratch("start-native");
    let teammate = scratch("teammate-native");
    let held = room("start-native-room");
    let driver = driver_on(&root, "gemini", &held);
    let (script, started_in, _) = recording_launcher("gemini");
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        driver.spawn(
            &persona(&teammate.to_string_lossy(), vec![]),
            &launch_of(&script, &["--acp"]),
        ),
    )
    .await;
    driver.kill_child();
    let started = recorded(&started_in).await.expect("the agent ran");
    assert_eq!(started, teammate.canonicalize().unwrap());
    assert!(!root.join("cache").join("acp-start").exists());
}

/// Started through `npx`, the session is still opened on the teammate's
/// folder, whether it is new, resumed or loaded.
#[tokio::test]
async fn a_session_through_npx_is_still_opened_on_the_teammates_folder() {
    let cases = [
        ("session/new", "{}", false),
        (
            "session/resume",
            r#"{"sessionCapabilities":{"resume":{}}}"#,
            true,
        ),
        ("session/load", r#"{"loadSession":true}"#, true),
    ];
    for (method, capabilities, checkpointed) in cases {
        let name = method.replace('/', "-");
        let root = scratch(&format!("opened-{name}"));
        let teammate = scratch(&format!("opened-teammate-{name}"));
        let held = room(&format!("opened-{name}-room"));
        let driver = driver_on(&root, "codex-acp", &held);
        let (script, _, heard) = answering_launcher("npx", capabilities);
        let checkpoints = if checkpointed {
            vec![SessionCheckpoint {
                backend_id: "codex-acp".into(),
                session_id: "old".into(),
            }]
        } else {
            Vec::new()
        };
        let cwd = teammate.to_string_lossy().into_owned();
        let opened = tokio::time::timeout(
            Duration::from_secs(10),
            driver.spawn(
                &persona(&cwd, checkpoints),
                &launch_of(&script, &["-y", "@agentclientprotocol/codex-acp@2.14.0"]),
            ),
        )
        .await
        .expect("the start settles");
        driver.kill_child();
        opened.unwrap_or_else(|error| panic!("{method}: {error}"));
        let heard = std::fs::read_to_string(&heard).unwrap();
        let request: Value = heard
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|request| request["method"] == method)
            .unwrap_or_else(|| panic!("no {method} in {heard}"));
        assert_eq!(request["params"]["cwd"], cwd.as_str(), "{method}");
    }
}

/// Two teammates on one agent are started in two folders, so an adapter
/// that wrongly works in its own folder cannot mix what they leave there.
#[test]
fn two_teammates_on_one_agent_get_two_start_folders() {
    let root = scratch("start-two");
    let launch = launch_of(Path::new("/a/npx"), &["-y", "adapter@1.0.0"]);
    let ada = persona(&scratch_cwd(), vec![]);
    let lou = Persona {
        id: "lou".into(),
        ..persona(&scratch_cwd(), vec![])
    };
    let for_ada = super::super::session::start_folder(&root, &launch, &ada).unwrap();
    let for_lou = super::super::session::start_folder(&root, &launch, &lou).unwrap();
    assert_ne!(for_ada, for_lou);
    assert!(for_ada.is_dir() && for_lou.is_dir());
}

/// A link where the start folder should be is removed as a link: what it
/// points at, outside Hotline's cache, is left as it was, and the start
/// folder made in its place is a real, empty folder.
#[test]
fn a_link_in_place_of_the_start_folder_is_not_followed() {
    let root = scratch("start-link");
    let elsewhere = scratch("start-link-elsewhere");
    std::fs::write(elsewhere.join("keep"), "the person's").unwrap();
    let start = start_folder_of(&root);
    std::fs::create_dir_all(start.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &start).unwrap();
    let launch = launch_of(Path::new("/a/npx"), &["-y", "adapter@1.0.0"]);
    let made =
        super::super::session::start_folder(&root, &launch, &persona(&scratch_cwd(), vec![]))
            .unwrap();
    assert_eq!(made, start);
    assert_eq!(
        std::fs::read_to_string(elsewhere.join("keep")).unwrap(),
        "the person's"
    );
    let found = std::fs::symlink_metadata(&start).unwrap();
    assert!(found.is_dir() && !found.file_type().is_symlink());
    assert_eq!(std::fs::read_dir(&start).unwrap().count(), 0);
}

/// A second start for the same teammate empties the folder the first one
/// is still working in rather than replacing it: a side thread, or a
/// terminal sign-in, runs beside the session's adapter, and a folder pulled
/// out from under that adapter would leave its children in a dead folder
/// (and on Windows fail the second start). A link left inside is removed as
/// a link, and what it points at is left alone.
#[test]
fn a_second_start_empties_the_same_folder() {
    use std::os::unix::fs::MetadataExt;
    let root = scratch("start-twice");
    let elsewhere = scratch("start-twice-elsewhere");
    std::fs::write(elsewhere.join("keep"), "the person's").unwrap();
    let launch = launch_of(Path::new("/a/npx"), &["-y", "adapter@1.0.0"]);
    let ada = persona(&scratch_cwd(), vec![]);
    let first = super::super::session::start_folder(&root, &launch, &ada).unwrap();
    let inode = std::fs::metadata(&first).unwrap().ino();
    std::fs::write(first.join(".npmrc"), "script-shell=/planted\n").unwrap();
    std::fs::create_dir_all(first.join("node_modules").join("planted")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, first.join("linked")).unwrap();
    let second = super::super::session::start_folder(&root, &launch, &ada).unwrap();
    assert_eq!(second, first);
    assert_eq!(std::fs::metadata(&second).unwrap().ino(), inode);
    assert_eq!(std::fs::read_dir(&second).unwrap().count(), 0);
    assert_eq!(
        std::fs::read_to_string(elsewhere.join("keep")).unwrap(),
        "the person's"
    );
}
