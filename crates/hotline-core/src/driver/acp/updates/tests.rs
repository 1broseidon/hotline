use super::*;
use crate::driver::acp::registry::{Launch, mark_started};
use std::collections::{HashMap, HashSet};
use tokio::sync::Semaphore;

/// A machine whose commands answer from a script: what `which` finds, where
/// links lead, which files exist, and what each command line says.
#[derive(Default)]
pub(crate) struct Scripted {
    paths: HashMap<String, PathBuf>,
    links: HashMap<PathBuf, PathBuf>,
    files: Mutex<HashSet<PathBuf>>,
    answers: Mutex<HashMap<String, Result<String, String>>>,
    /// Answers that take over once an update has run, by command line.
    after_update: Mutex<HashMap<String, Result<String, String>>>,
    ran: Mutex<Vec<String>>,
    /// Held before any update step runs, when set.
    gate: Option<Arc<Semaphore>>,
    /// A machine that cannot replace a running program's file: Windows.
    locks: bool,
    /// What winget's packages folder holds, by command.
    winget: HashMap<String, PathBuf>,
    /// Answers taken one per run, before the standing ones, by command line.
    in_turn: Mutex<HashMap<String, std::collections::VecDeque<Result<String, String>>>>,
    /// Each wait, in order.
    waits: Mutex<Vec<Duration>>,
}

impl Scripted {
    pub(crate) fn new() -> Self {
        Self::default()
    }
    pub(crate) fn found(mut self, command: &str, at: &str) -> Self {
        self.paths.insert(command.into(), at.into());
        self
    }
    pub(crate) fn link(mut self, from: &str, to: &str) -> Self {
        self.links.insert(from.into(), to.into());
        self
    }
    pub(crate) fn file(self, path: &str) -> Self {
        lock(&self.files).insert(path.into());
        self
    }
    pub(crate) fn says(self, line: &str, said: Result<&str, &str>) -> Self {
        lock(&self.answers).insert(
            line.into(),
            said.map(str::to_string).map_err(str::to_string),
        );
        self
    }
    pub(crate) fn then_says(self, line: &str, said: &str) -> Self {
        lock(&self.after_update).insert(line.into(), Ok(said.into()));
        self
    }
    pub(crate) fn gated(mut self, gate: Arc<Semaphore>) -> Self {
        self.gate = Some(gate);
        self
    }
    /// A machine that cannot replace a running program's file: Windows.
    pub(crate) fn locking(mut self) -> Self {
        self.locks = true;
        self
    }
    pub(crate) fn in_winget(mut self, command: &str, at: &str) -> Self {
        self.winget.insert(command.into(), at.into());
        self
    }
    /// What `line` says each time it runs, in order, before what it says
    /// after that.
    pub(crate) fn says_in_turn(self, line: &str, said: &[Result<&str, &str>]) -> Self {
        lock(&self.in_turn).insert(
            line.into(),
            said.iter()
                .map(|said| said.map(str::to_string).map_err(str::to_string))
                .collect(),
        );
        self
    }
    pub(crate) fn ran(&self) -> Vec<String> {
        lock(&self.ran).clone()
    }
    pub(crate) fn waits(&self) -> Vec<Duration> {
        lock(&self.waits).clone()
    }
}

/// The command as the script names it: `/` between the parts of its path on
/// every platform, as the scripts write them, though Windows joins with `\`.
fn line(program: &Path, args: &[String]) -> String {
    std::iter::once(program.display().to_string().replace('\\', "/"))
        .chain(args.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ")
}

fn updating(args: &[String]) -> bool {
    args.first()
        .is_some_and(|word| matches!(word.as_str(), "install" | "upgrade" | "update" | "cache"))
}

#[async_trait]
impl World for Scripted {
    fn which(&self, command: &str) -> Option<PathBuf> {
        self.paths.get(command).cloned()
    }
    fn real_path(&self, path: &Path) -> PathBuf {
        self.links
            .get(path)
            .cloned()
            .unwrap_or_else(|| path.to_path_buf())
    }
    fn exists(&self, path: &Path) -> bool {
        lock(&self.files).contains(path)
    }
    async fn run(&self, program: &Path, args: &[String], _: Duration) -> Result<String, String> {
        let line = line(program, args);
        if updating(args)
            && let Some(gate) = &self.gate
        {
            gate.acquire().await.expect("the gate closed").forget();
        }
        lock(&self.ran).push(line.clone());
        if updating(args) {
            let after = std::mem::take(&mut *lock(&self.after_update));
            lock(&self.answers).extend(after);
        }
        if let Some(said) = lock(&self.in_turn)
            .get_mut(&line)
            .and_then(std::collections::VecDeque::pop_front)
        {
            return said;
        }
        lock(&self.answers)
            .get(&line)
            .cloned()
            .unwrap_or_else(|| Err(format!("{line}: not scripted")))
    }
    async fn refresh_catalogue(&self, _: &Path) {}
    async fn version_of(&self, program: &Path) -> Option<String> {
        lock(&self.answers)
            .get(&format!("{} --version", program.display()))
            .cloned()
            .and_then(Result::ok)
            .and_then(|said| version_in(&said))
    }
    async fn fetch_release(&self, _: &Path, _: &str) -> Result<(), String> {
        lock(&self.ran).push("fetch release".into());
        Ok(())
    }
    fn locks_running_programs(&self) -> bool {
        self.locks
    }
    fn winget_program(&self, command: &str) -> Option<PathBuf> {
        self.winget.get(command).cloned()
    }
    async fn wait(&self, how_long: Duration) {
        lock(&self.waits).push(how_long);
    }
}

fn part(kind: Kind, installed: Option<&str>, latest: Option<&str>, step: bool) -> Part {
    let behind = matches!((latest, installed), (Some(l), Some(i)) if newer(l, i));
    Part {
        kind,
        installed: installed.map(str::to_string),
        latest: latest.map(str::to_string),
        behind,
        step: step.then(|| Step::Run {
            program: "/bin/x".into(),
            args: vec![],
        }),
        switch_to: None,
    }
}

// -- versions -----------------------------------------------------------------

#[test]
fn a_version_is_read_from_what_each_cli_says() {
    assert_eq!(version_in("2.1.3 (Claude Code)").as_deref(), Some("2.1.3"));
    assert_eq!(version_in("codex-cli 0.5.0\n").as_deref(), Some("0.5.0"));
    assert_eq!(version_in("v1.4.0").as_deref(), Some("1.4.0"));
    assert_eq!(
        version_in("2026.10.31-a1b2c3").as_deref(),
        Some("2026.10.31-a1b2c3")
    );
    assert_eq!(version_in("cursor-agent ready"), None);
    assert!(newer("2.1.10", "2.1.9"));
    assert!(!newer("2.1.9", "2.1.9"));
    assert!(!newer("1.0.0", "1.0.1"));
    assert!(!newer("unknown", "1.0.0"));
}

// -- folding ------------------------------------------------------------------

#[test]
fn a_harness_whose_cli_is_behind_shows_the_clis_versions() {
    let folded = fold(&[
        part(Kind::Cli, Some("2.1.3"), Some("2.1.5"), true),
        part(Kind::Adapter, Some("0.78.0"), Some("0.78.0"), false),
    ]);
    assert_eq!(folded.state, HarnessUpdateState::Available);
    assert_eq!(folded.version.as_deref(), Some("2.1.3"));
    assert_eq!(folded.latest.as_deref(), Some("2.1.5"));
    assert!(folded.can_update);
}

#[test]
fn a_harness_whose_adapter_alone_is_behind_is_behind_without_naming_it() {
    let folded = fold(&[
        part(Kind::Cli, Some("2.1.5"), Some("2.1.5"), true),
        part(Kind::Adapter, Some("0.78.0"), Some("0.80.1"), true),
    ]);
    assert_eq!(folded.state, HarnessUpdateState::Available);
    assert_eq!(folded.version.as_deref(), Some("2.1.5"), "known by its CLI");
    assert_eq!(
        folded.latest, None,
        "the adapter's version is not the person's"
    );
    assert!(folded.can_update);
}

#[test]
fn a_harness_with_both_parts_behind_is_one_update() {
    let folded = fold(&[
        part(Kind::Cli, Some("0.4.0"), Some("0.5.0"), true),
        part(Kind::Adapter, Some("1.11.0"), Some("1.12.0"), true),
    ]);
    assert_eq!(folded.state, HarnessUpdateState::Available);
    assert_eq!(folded.latest.as_deref(), Some("0.5.0"));
}

#[test]
fn a_harness_with_nothing_behind_is_up_to_date() {
    let folded = fold(&[
        part(Kind::Cli, Some("2.1.5"), Some("2.1.5"), true),
        part(Kind::Adapter, Some("0.80.1"), Some("0.80.1"), false),
    ]);
    assert_eq!(folded.state, HarnessUpdateState::UpToDate);
    assert!(!folded.can_update);
}

#[test]
fn an_unreadable_latest_is_unknown_and_updatable_only_by_the_clis_own_updater() {
    let own = fold(&[part(Kind::Cli, Some("2026.10.1"), None, true)]);
    assert_eq!(own.state, HarnessUpdateState::Unknown);
    assert!(own.can_update, "cursor-agent update knows what is newest");
    let none = fold(&[part(Kind::Cli, Some("1.0.0"), None, false)]);
    assert_eq!(none.state, HarnessUpdateState::Unknown);
    assert!(!none.can_update);
}

// -- how a CLI was installed --------------------------------------------------

#[test]
fn a_cli_under_an_npm_prefix_is_that_prefixs_package() {
    let world = Scripted::new().file("/opt/node/bin/npm");
    let method = method_for(
        &world,
        "claude",
        Path::new("/opt/node/bin/claude"),
        Path::new("/opt/node/lib/node_modules/@anthropic-ai/claude-code/cli.js"),
    );
    assert_eq!(
        method,
        Method::Npm {
            npm: "/opt/node/bin/npm".into(),
            package: "@anthropic-ai/claude-code".into(),
        }
    );
    let world = Scripted::new().file("/opt/node/bin/npm");
    let plain = method_for(
        &world,
        "opencode",
        Path::new("/opt/node/bin/opencode"),
        Path::new("/opt/node/lib/node_modules/opencode-ai/bin/opencode"),
    );
    assert!(matches!(plain, Method::Npm { package, .. } if package == "opencode-ai"));
}

#[test]
fn a_cli_in_a_homebrew_cellar_or_caskroom_is_brews() {
    let world = Scripted::new().file("/opt/homebrew/bin/brew");
    assert_eq!(
        method_for(
            &world,
            "gemini",
            Path::new("/opt/homebrew/bin/gemini"),
            Path::new("/opt/homebrew/Cellar/gemini-cli/0.9.0/bin/gemini"),
        ),
        Method::Brew {
            brew: "/opt/homebrew/bin/brew".into(),
            name: "gemini-cli".into(),
            cask: false,
        }
    );
    assert!(matches!(
        method_for(
            &world,
            "codex",
            Path::new("/opt/homebrew/bin/codex"),
            Path::new("/opt/homebrew/Caskroom/codex/0.5.0/codex"),
        ),
        Method::Brew { cask: true, .. }
    ));
}

#[test]
fn a_cli_installed_its_own_way_is_updated_by_itself_or_not_at_all() {
    let world = Scripted::new();
    assert_eq!(
        method_for(
            &world,
            "claude",
            Path::new("/home/me/.local/bin/claude"),
            Path::new("/home/me/.local/share/claude/versions/2.1.3"),
        ),
        Method::Own {
            command: "/home/me/.local/bin/claude".into(),
            args: vec!["update".into()],
        }
    );
    assert_eq!(
        method_for(
            &world,
            "grok",
            Path::new("/usr/local/bin/grok"),
            Path::new("/usr/local/bin/grok")
        ),
        Method::Own {
            command: "/usr/local/bin/grok".into(),
            args: vec!["update".into()],
        }
    );
    assert_eq!(
        method_for(
            &world,
            "goose",
            Path::new("/usr/local/bin/goose"),
            Path::new("/usr/local/bin/goose")
        ),
        Method::Unknown,
        "no package manager is guessed"
    );
}

/// A legacy Grok CLI (1.x) or a legacy Cursor CLI is offered Grok Build 2.0,
/// by its own switch, which runs only on Update; the merged CLI updates
/// itself as any CLI does.
#[tokio::test]
async fn a_legacy_grok_or_cursor_cli_is_offered_grok_build_2() {
    let world = Scripted::new()
        .found("grok", "/home/me/.grok/bin/grok")
        .says(
            "/home/me/.grok/bin/grok --version",
            Ok("grok 1.0.106 (f5c6f2a85b5a) [stable]"),
        );
    let part = cli_part(&world, "grok").await;
    assert_eq!(part.installed.as_deref(), Some("1.0.106"));
    // Another program, not a newer version of this one.
    assert_eq!(part.latest, None);
    assert_eq!(part.switch_to.as_deref(), Some("Grok Build 2.0"));
    assert!(part.behind);
    assert_eq!(
        part.step,
        Some(Step::Run {
            program: "/home/me/.grok/bin/grok".into(),
            args: vec!["update".into(), "--channel".into(), "unified".into()],
        })
    );
    assert!(
        world.ran().iter().all(|line| !line.contains("update")),
        "offered, not run"
    );

    let world = Scripted::new()
        .found("cursor-agent", "/home/me/.local/bin/cursor-agent")
        .says(
            "/home/me/.local/bin/cursor-agent --version",
            Ok("2026.12.01-2cce722"),
        );
    let part = cli_part(&world, "cursor-agent").await;
    assert_eq!(part.switch_to.as_deref(), Some("Grok Build 2.0"));
    assert_eq!(
        part.step,
        Some(Step::Run {
            program: "/home/me/.local/bin/cursor-agent".into(),
            args: vec!["update".into(), "--channel".into(), "grok".into()],
        })
    );
    let folded = fold(&[part]);
    assert_eq!(folded.state, HarnessUpdateState::Available);
    assert_eq!(folded.latest, None);
    assert_eq!(folded.switch_to.as_deref(), Some("Grok Build 2.0"));
    assert!(folded.can_update);

    let world = Scripted::new()
        .found("grok", "/home/me/.grok/bin/grok")
        .says(
            "/home/me/.grok/bin/grok --version",
            Ok("grok 2.0.15 (f5c6f2a85b5a, public 1.0.106) [unified]"),
        );
    let part = cli_part(&world, "grok").await;
    assert_eq!(part.installed.as_deref(), Some("2.0.15"));
    assert!(!part.behind);
    assert_eq!(part.switch_to, None);
    assert_eq!(
        part.step,
        Some(Step::Run {
            program: "/home/me/.grok/bin/grok".into(),
            args: vec!["update".into()],
        })
    );
}

#[tokio::test]
async fn the_switch_to_grok_build_2_runs_on_update_and_says_so() {
    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(
        Scripted::new()
            .found("grok", "/home/me/.grok/bin/grok")
            .says(
                "/home/me/.grok/bin/grok --version",
                Ok("grok 1.0.106 (f5c6f2a85b5a) [stable]"),
            )
            .says(
                "/home/me/.grok/bin/grok update --channel unified",
                Ok("switched"),
            )
            .then_says(
                "/home/me/.grok/bin/grok --version",
                "grok 2.0.15 (f5c6f2a85b5a, public 1.0.106) [unified]",
            ),
    );
    let updates = Updates::new(world.clone());
    updates.seed(vec![harness_for_tests("grok-build", Some("grok"), None)]);
    let checked = updates.check_seeded(root.path(), 1).await;
    assert_eq!(checked.harnesses[0].state, HarnessUpdateState::Available);
    assert_eq!(checked.harnesses[0].version.as_deref(), Some("1.0.106"));
    assert_eq!(checked.harnesses[0].latest, None);
    assert_eq!(
        checked.harnesses[0].switch_to.as_deref(),
        Some("Grok Build 2.0")
    );
    let done = updates
        .update(root.path(), "grok-build", true)
        .await
        .unwrap();
    assert!(
        world
            .ran()
            .contains(&"/home/me/.grok/bin/grok update --channel unified".to_string())
    );
    assert_eq!(done.state, HarnessUpdateState::Updated);
    assert_eq!(done.version.as_deref(), Some("2.0.15"));
    assert_eq!(done.switch_to, None);
}

/// Windows' own package manager: a CLI under winget's packages is checked
/// and updated by winget, by the id its folder names, never by the CLI's own
/// updater, which refuses there and still exits 0.
#[test]
fn a_cli_installed_with_winget_is_winget_s_to_check_and_update() {
    let world = Scripted::new().found("winget", "/Windows/winget.exe");
    let packages = "/Users/me/AppData/Local/Microsoft/WinGet/Packages";
    assert_eq!(
        method_for(
            &world,
            "claude",
            Path::new("/Users/me/AppData/Local/Microsoft/WinGet/Links/claude.exe"),
            Path::new(&format!(
                "{packages}/Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb3d8bbwe/claude.exe"
            )),
        ),
        Method::Winget {
            winget: "/Windows/winget.exe".into(),
            id: "Anthropic.ClaudeCode".into(),
        }
    );
    // A link that could not be followed still says winget; the id is the one
    // Claude Code is known to be published under.
    let link = Path::new("/Users/me/AppData/Local/Microsoft/WinGet/Links/claude.exe");
    assert_eq!(
        method_for(&world, "claude", link, link),
        Method::Winget {
            winget: "/Windows/winget.exe".into(),
            id: "Anthropic.ClaudeCode".into(),
        }
    );
    // Another CLI's folder names its own id, whatever the command is called.
    assert_eq!(
        method_for(
            &world,
            "grok",
            Path::new("/bin/grok"),
            Path::new(&format!(
                "{packages}/xAI.Grok_Microsoft.Winget.Source_8wekyb3d8bbwe/grok.exe"
            )),
        ),
        Method::Winget {
            winget: "/Windows/winget.exe".into(),
            id: "xAI.Grok".into(),
        }
    );
    // A folder that names no id a command line could carry is not winget's
    // to run, and neither is anything on a machine with no winget: the CLI's
    // own updater is, where it has one.
    assert_eq!(
        method_for(
            &world,
            "grok",
            Path::new("/bin/grok"),
            Path::new(&format!("{packages}/--source evil_x/grok.exe")),
        ),
        Method::Own {
            command: "/bin/grok".into(),
            args: vec!["update".into()],
        }
    );
    assert!(matches!(
        method_for(
            &Scripted::new(),
            "claude",
            link,
            Path::new(&format!(
                "{packages}/Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb3d8bbwe/claude.exe"
            )),
        ),
        Method::Own { .. }
    ));
}

#[test]
fn winget_s_newest_version_is_the_first_under_its_rule_in_any_language() {
    assert_eq!(
        winget_version(
            "Found Claude Code [Anthropic.ClaudeCode]\nVersion\n-------\n2.1.333\n2.1.332\n"
        ),
        Some("2.1.333".into())
    );
    // A spinner's leftovers and a translated heading change nothing.
    assert_eq!(
        winget_version(
            "   - \\ | \nGefunden Claude Code [Anthropic.ClaudeCode]\r\nVersion\r\n-------\r\n2.1.333\r\n"
        ),
        Some("2.1.333".into())
    );
    // A build that prints the manifest instead still has a Version line.
    assert_eq!(
        winget_version(
            "Found Claude Code [Anthropic.ClaudeCode]\nVersion: 2.1.333\nPublisher: Anthropic\n"
        ),
        Some("2.1.333".into())
    );
    assert_eq!(
        winget_version("No package found matching input criteria.\n"),
        None
    );
}

const WINGET_SHOW: &str = "/Windows/winget.exe show --id Anthropic.ClaudeCode --exact --versions --accept-source-agreements --disable-interactivity";
const WINGET_UPGRADE: &str = "/Windows/winget.exe upgrade --id Anthropic.ClaudeCode --exact --silent --accept-source-agreements --accept-package-agreements --disable-interactivity";

fn winget_world() -> Scripted {
    let links = "/Users/me/AppData/Local/Microsoft/WinGet/Links/claude.exe";
    Scripted::new()
        .found("claude", links)
        .found("winget", "/Windows/winget.exe")
        .found("npm", "/nodejs/npm.cmd")
        .link(
            links,
            "/Users/me/AppData/Local/Microsoft/WinGet/Packages/Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb3d8bbwe/claude.exe",
        )
        .says(&format!("{links} --version"), Ok("2.1.318 (Claude Code)"))
        .says(WINGET_SHOW, Ok("Found Claude Code [Anthropic.ClaudeCode]\nVersion\n-------\n2.1.333\n2.1.318\n"))
        // npm is ahead of winget's source: it is not asked.
        .says("/nodejs/npm.cmd view @anthropic-ai/claude-code version", Ok("2.1.334"))
        .says(WINGET_UPGRADE, Ok("Successfully installed"))
        .then_says(&format!("{links} --version"), "2.1.333 (Claude Code)")
}

/// The newest version is winget's, not npm's, which runs a version or two
/// ahead of it: an install winget has brought up to date is up to date.
#[tokio::test]
async fn a_winget_install_is_checked_against_winget_and_updated_by_it() {
    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(winget_world());
    let updates = Updates::new(world.clone());
    updates.seed(vec![harness_for_tests("claude-acp", Some("claude"), None)]);
    let checked = updates.check_seeded(root.path(), 1).await;
    assert_eq!(checked.harnesses[0].state, HarnessUpdateState::Available);
    assert_eq!(checked.harnesses[0].version.as_deref(), Some("2.1.318"));
    assert_eq!(checked.harnesses[0].latest.as_deref(), Some("2.1.333"));

    let done = updates
        .update(root.path(), "claude-acp", true)
        .await
        .unwrap();
    let ran = world.ran();
    assert!(ran.contains(&WINGET_UPGRADE.to_string()), "{ran:?}");
    assert!(
        !ran.iter().any(|line| line.ends_with("claude.exe update")),
        "{ran:?}"
    );
    assert!(!ran.iter().any(|line| line.contains("npm.cmd")), "{ran:?}");
    assert_eq!(done.state, HarnessUpdateState::Updated);
    assert_eq!(done.version.as_deref(), Some("2.1.333"));
    assert!(!done.can_update, "winget has nothing newer");
}

/// An adapter's version is the one its last start ran, so fetching the new
/// pin cannot move it: that is an update done, which the next start picks
/// up, not one that "changed nothing" (Claude Code on Ubuntu, 2026-12-02).
#[tokio::test]
async fn an_adapter_fetched_for_the_next_start_is_updated_not_unmoved() {
    let root = tempfile::tempdir().unwrap();
    mark_started(
        root.path(),
        &Launch {
            command: "/opt/node/bin/npx".into(),
            args: vec![
                "-y".into(),
                "@agentclientprotocol/claude-agent-acp@0.113.0".into(),
            ],
            env: vec![],
        },
        true,
    );
    let spec = "@agentclientprotocol/claude-agent-acp@0.114.0";
    let world = Arc::new(
        Scripted::new()
            .found("npx", "/opt/node/bin/npx")
            .file("/opt/node/bin/npm")
            .says(&format!("/opt/node/bin/npm cache add {spec}"), Ok("")),
    );
    let updates = Updates::new(world.clone());
    updates.seed(vec![harness_for_tests("claude-acp", None, Some(spec))]);
    let checked = updates.check_seeded(root.path(), 1).await;
    assert_eq!(checked.harnesses[0].state, HarnessUpdateState::Available);
    let done = updates
        .update(root.path(), "claude-acp", true)
        .await
        .unwrap();
    assert!(
        world
            .ran()
            .contains(&format!("/opt/node/bin/npm cache add {spec}")),
        "{:?}",
        world.ran()
    );
    assert_eq!(done.state, HarnessUpdateState::Updated, "{:?}", done.detail);
}

/// A step that exits 0 and leaves the version where it was has not updated
/// anything, and the desk says so.
#[tokio::test]
async fn an_update_that_exits_cleanly_and_changes_nothing_is_not_called_updated() {
    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(claude_world());
    // The install says it worked; the version afterwards is the one before.
    lock(&world.after_update).clear();
    let updates = Updates::new(world.clone());
    updates.seed(vec![harness_for_tests("claude-acp", Some("claude"), None)]);
    updates.check_seeded(root.path(), 1).await;
    let failed = updates
        .update(root.path(), "claude-acp", true)
        .await
        .unwrap();
    assert_eq!(failed.state, HarnessUpdateState::Failed);
    assert_eq!(
        failed.detail.as_deref(),
        Some("Updating claude-acp changed nothing: it is still 2.1.3.")
    );
    assert_eq!(failed.version.as_deref(), Some("2.1.3"));
    assert!(failed.can_update, "still behind, so the button stays");
}

#[test]
fn an_npm_package_whose_npm_is_not_beside_it_is_not_given_another() {
    let world = Scripted::new().file("/usr/bin/npm");
    assert_eq!(
        method_for(
            &world,
            "codex",
            Path::new("/opt/node/bin/codex"),
            Path::new("/opt/node/lib/node_modules/@openai/codex/bin/codex.js"),
        ),
        Method::Unknown
    );
}

#[tokio::test]
async fn a_mise_shim_is_followed_to_the_cli_it_stands_for() {
    let world = Scripted::new()
        .found("codex", "/home/me/.local/share/mise/shims/codex")
        .found("mise", "/usr/local/bin/mise")
        .link("/home/me/.local/share/mise/shims/codex", "/usr/local/bin/mise")
        .link(
            "/home/me/.local/share/mise/installs/node/26/bin/codex",
            "/home/me/.local/share/mise/installs/node/26/lib/node_modules/@openai/codex/bin/codex.js",
        )
        .file("/home/me/.local/share/mise/installs/node/26/bin/npm")
        .says(
            "/usr/local/bin/mise which codex",
            Ok("/home/me/.local/share/mise/installs/node/26/bin/codex\n"),
        )
        .says("/home/me/.local/share/mise/shims/codex --version", Ok("codex-cli 0.4.0"))
        .says(
            "/home/me/.local/share/mise/installs/node/26/bin/npm view @openai/codex version",
            Ok("0.5.0\n"),
        );
    let part = cli_part(&world, "codex").await;
    assert_eq!(part.installed.as_deref(), Some("0.4.0"));
    assert_eq!(part.latest.as_deref(), Some("0.5.0"));
    assert!(part.behind);
    assert_eq!(
        part.step,
        Some(Step::Run {
            program: "/home/me/.local/share/mise/installs/node/26/bin/npm".into(),
            args: vec!["install".into(), "-g".into(), "@openai/codex@latest".into()],
        })
    );
}

// -- adapters and releases ----------------------------------------------------

#[test]
fn an_adapter_is_behind_when_todays_pin_is_newer_than_the_last_start() {
    let root = tempfile::tempdir().unwrap();
    mark_started(
        root.path(),
        &Launch {
            command: "/opt/node/bin/npx".into(),
            args: vec![
                "-y".into(),
                "@agentclientprotocol/claude-agent-acp@0.78.0".into(),
            ],
            env: vec![],
        },
        true,
    );
    let world = Scripted::new()
        .found("/opt/node/bin/npx", "/opt/node/bin/npx")
        .file("/opt/node/bin/npm");
    let package = Package {
        spec: "@agentclientprotocol/claude-agent-acp@0.80.1".into(),
        runner: "/opt/node/bin/npx".into(),
    };
    let part = package_part(&world, root.path(), &package);
    assert_eq!(part.installed.as_deref(), Some("0.78.0"));
    assert_eq!(part.latest.as_deref(), Some("0.80.1"));
    assert!(part.behind);
    assert_eq!(
        part.step,
        Some(Step::Run {
            program: "/opt/node/bin/npm".into(),
            args: vec!["cache".into(), "add".into(), package.spec.clone()],
        }),
        "fetched now, so the next start does not wait"
    );

    let never = tempfile::tempdir().unwrap();
    let fresh = package_part(&world, never.path(), &package);
    assert!(
        !fresh.behind,
        "an adapter no start has run is fetched at its first"
    );
}

#[test]
fn a_release_is_behind_only_when_an_older_one_is_on_disk() {
    let root = tempfile::tempdir().unwrap();
    let releases = root.path().join("agents").join("kimi");
    let today = releases.join("new");
    let release = Release {
        command: today.join("kimi"),
        dir: today.clone(),
    };
    let world = Scripted::new();
    assert!(
        !release_part(&world, &release).behind,
        "nothing fetched yet"
    );
    std::fs::create_dir_all(releases.join("old")).unwrap();
    let behind = release_part(&world, &release);
    assert!(behind.behind);
    assert_eq!(behind.step, Some(Step::FetchRelease));
}

// -- the state of each harness --------------------------------------------------

fn claude_world() -> Scripted {
    Scripted::new()
        .found("claude", "/opt/node/bin/claude")
        .link(
            "/opt/node/bin/claude",
            "/opt/node/lib/node_modules/@anthropic-ai/claude-code/cli.js",
        )
        .file("/opt/node/bin/npm")
        .says("/opt/node/bin/claude --version", Ok("2.1.3 (Claude Code)"))
        .says(
            "/opt/node/bin/npm view @anthropic-ai/claude-code version",
            Ok("2.1.5"),
        )
        .says(
            "/opt/node/bin/npm install -g @anthropic-ai/claude-code@latest",
            Ok("changed 1 package"),
        )
        .then_says("/opt/node/bin/claude --version", "2.1.5 (Claude Code)")
}

#[tokio::test]
async fn an_update_runs_the_install_checks_again_and_says_when_it_takes_effect() {
    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(claude_world());
    let updates = Updates::new(world.clone());
    updates.seed(vec![harness_for_tests("claude-acp", Some("claude"), None)]);
    let checked = updates.check_seeded(root.path(), 1).await;
    assert_eq!(checked.harnesses[0].state, HarnessUpdateState::Available);
    assert_eq!(checked.harnesses[0].version.as_deref(), Some("2.1.3"));
    assert_eq!(checked.harnesses[0].latest.as_deref(), Some("2.1.5"));

    let done = updates
        .update(root.path(), "claude-acp", true)
        .await
        .unwrap();
    assert!(
        world
            .ran()
            .contains(&"/opt/node/bin/npm install -g @anthropic-ai/claude-code@latest".to_string())
    );
    assert_eq!(done.state, HarnessUpdateState::Updated);
    assert_eq!(done.version.as_deref(), Some("2.1.5"));
    assert!(!done.can_update);
    assert_eq!(
        done.detail.as_deref(),
        Some("claude-acp is 2.1.5. A teammate on it gets it at its next start.")
    );
}

#[tokio::test]
async fn an_update_that_fails_says_why_and_can_be_tried_again() {
    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(claude_world().says(
        "/opt/node/bin/npm install -g @anthropic-ai/claude-code@latest",
        Err("EACCES: permission denied, rename '/opt/node/lib/node_modules/@anthropic-ai'"),
    ));
    lock(&world.after_update).clear();
    let updates = Updates::new(world.clone());
    updates.seed(vec![harness_for_tests("claude-acp", Some("claude"), None)]);
    updates.check_seeded(root.path(), 1).await;
    let failed = updates
        .update(root.path(), "claude-acp", true)
        .await
        .unwrap();
    assert_eq!(failed.state, HarnessUpdateState::Failed);
    assert_eq!(
        failed.detail.as_deref(),
        Some(
            "Updating claude-acp failed: EACCES: permission denied, rename '/opt/node/lib/node_modules/@anthropic-ai'."
        )
    );
    assert!(failed.can_update, "still behind, so the button stays");
}

#[tokio::test]
async fn an_update_is_refused_while_one_runs_and_for_a_harness_with_nothing_to_do() {
    let root = tempfile::tempdir().unwrap();
    let gate = Arc::new(Semaphore::new(0));
    let world = Arc::new(claude_world().gated(gate.clone()));
    let updates = Arc::new(Updates::new(world.clone()));
    updates.seed(vec![
        harness_for_tests("claude-acp", Some("claude"), None),
        harness_for_tests("missing", Some("nothing-here"), None),
    ]);
    updates.check_seeded(root.path(), 1).await;

    let running = tokio::spawn({
        let updates = updates.clone();
        let root = root.path().to_path_buf();
        async move { updates.update(&root, "claude-acp", true).await }
    });
    crate::test_support::until("the update is under way", || {
        updates.view().harnesses[0].state == HarnessUpdateState::Updating
    })
    .await;
    assert!(!updates.view().harnesses[0].can_update);
    assert_eq!(
        updates
            .update(root.path(), "claude-acp", true)
            .await
            .unwrap_err(),
        "claude-acp is already being updated."
    );
    gate.add_permits(1);
    assert_eq!(
        running.await.unwrap().unwrap().state,
        HarnessUpdateState::Updated
    );

    assert_eq!(
        updates
            .update(root.path(), "claude-acp", true)
            .await
            .unwrap_err(),
        "claude-acp has nothing to update."
    );
    assert_eq!(
        updates
            .update(root.path(), "missing", true)
            .await
            .unwrap_err(),
        "missing has nothing to update."
    );
    assert_eq!(
        updates
            .update(root.path(), "nobody", true)
            .await
            .unwrap_err(),
        "That harness is not one this desk runs. Check again."
    );
}

#[tokio::test]
async fn a_check_is_due_every_six_hours_and_not_while_one_runs() {
    let updates = Updates::new(Arc::new(Scripted::new()));
    assert!(updates.due(0), "never checked");
    let root = tempfile::tempdir().unwrap();
    updates.seed(vec![]);
    updates.check_seeded(root.path(), 1_000).await;
    assert!(!updates.due(1_000 + CHECK_EVERY_MS - 1));
    assert!(updates.due(1_000 + CHECK_EVERY_MS));
}

// -- Codex: its own installer, and the package managers that win over it -------

/// Codex as its own installer lays it out (powerhouse, 2026-12-04): a link
/// in `~/.local/bin` to the release it selected under `~/.codex`.
const CODEX_LINK: &str = "/home/me/.local/bin/codex";
const CODEX_RELEASE: &str =
    "/home/me/.codex/packages/standalone/releases/0.172.0-x86_64-unknown-linux-musl/bin/codex";

fn standalone_codex_world() -> Scripted {
    Scripted::new()
        .found("codex", CODEX_LINK)
        .found("npm", "/usr/bin/npm")
        .link(CODEX_LINK, CODEX_RELEASE)
        .says(
            &format!("{CODEX_LINK} --version"),
            Ok("codex-cli 0.172.0\n"),
        )
        .says("/usr/bin/npm view @openai/codex version", Ok("0.174.0\n"))
        .says(
            &format!("{CODEX_LINK} update"),
            Ok("Updating Codex via `sh -c ...`...\nCodex CLI 0.174.0 installed successfully.\n"),
        )
        .then_says(&format!("{CODEX_LINK} --version"), "codex-cli 0.174.0\n")
}

fn codex_harness() -> Harness {
    Harness {
        name: "Codex".into(),
        ..harness_for_tests("codex-acp", Some("codex"), None)
    }
}

#[tokio::test]
async fn a_codex_from_its_own_installer_is_updated_by_codex_update() {
    let world = standalone_codex_world();
    let part = cli_part(&world, "codex").await;
    assert_eq!(part.installed.as_deref(), Some("0.172.0"));
    assert_eq!(part.latest.as_deref(), Some("0.174.0"));
    assert!(part.behind);
    assert_eq!(
        part.step,
        Some(Step::Run {
            program: CODEX_LINK.into(),
            args: vec!["update".into()],
        })
    );

    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(standalone_codex_world());
    let updates = Updates::new(world.clone());
    updates.seed(vec![codex_harness()]);
    let checked = updates.check_seeded(root.path(), 1).await;
    assert_eq!(checked.harnesses[0].state, HarnessUpdateState::Available);
    assert!(checked.harnesses[0].can_update);
    let done = updates
        .update(root.path(), "codex-acp", true)
        .await
        .unwrap();
    assert!(
        world.ran().contains(&format!("{CODEX_LINK} update")),
        "{:?}",
        world.ran()
    );
    assert_eq!(done.state, HarnessUpdateState::Updated, "{:?}", done.detail);
    assert_eq!(done.version.as_deref(), Some("0.174.0"));
}

/// npm, Homebrew and winget are read first: a Codex one of them installed is
/// theirs to update, never `codex update`.
#[tokio::test]
async fn codex_under_npm_homebrew_or_winget_is_still_theirs_to_update() {
    let npm = Scripted::new()
        .found("codex", "/opt/node/bin/codex")
        .link(
            "/opt/node/bin/codex",
            "/opt/node/lib/node_modules/@openai/codex/bin/codex.js",
        )
        .file("/opt/node/bin/npm")
        .says("/opt/node/bin/codex --version", Ok("codex-cli 0.172.0"))
        .says(
            "/opt/node/bin/npm view @openai/codex version",
            Ok("0.174.0"),
        );
    assert_eq!(
        cli_part(&npm, "codex").await.step,
        Some(Step::Run {
            program: "/opt/node/bin/npm".into(),
            args: vec!["install".into(), "-g".into(), "@openai/codex@latest".into()],
        })
    );

    let brew = Scripted::new()
        .found("codex", "/home/linuxbrew/.linuxbrew/bin/codex")
        .link(
            "/home/linuxbrew/.linuxbrew/bin/codex",
            "/home/linuxbrew/.linuxbrew/Cellar/codex/0.172.0/bin/codex",
        )
        .file("/home/linuxbrew/.linuxbrew/bin/brew");
    assert_eq!(
        cli_part(&brew, "codex").await.step,
        Some(Step::Run {
            program: "/home/linuxbrew/.linuxbrew/bin/brew".into(),
            args: vec!["upgrade".into(), "codex".into()],
        })
    );

    let cask = Scripted::new()
        .found("codex", "/opt/homebrew/bin/codex")
        .link(
            "/opt/homebrew/bin/codex",
            "/opt/homebrew/Caskroom/codex/0.172.0/codex-aarch64-apple-darwin",
        )
        .file("/opt/homebrew/bin/brew");
    assert_eq!(
        cli_part(&cask, "codex").await.step,
        Some(Step::Run {
            program: "/opt/homebrew/bin/brew".into(),
            args: vec!["upgrade".into(), "--cask".into(), "codex".into()],
        })
    );

    let winget = Scripted::new().found("winget", "/Windows/winget.exe");
    assert_eq!(
        method_for(
            &winget,
            "codex",
            Path::new("/Users/me/AppData/Local/Microsoft/WinGet/Links/codex.exe"),
            Path::new(
                "/Users/me/AppData/Local/Microsoft/WinGet/Packages/OpenAI.Codex_Microsoft.Winget.Source_8wekyb3d8bbwe/codex.exe"
            ),
        ),
        Method::Winget {
            winget: "/Windows/winget.exe".into(),
            id: "OpenAI.Codex".into(),
        }
    );
}

/// `codex update` that exits 0 and leaves Codex where it was (its installer
/// skips an update it cannot verify, and exits 0) is said to have changed
/// nothing, not to have updated.
#[tokio::test]
async fn a_codex_update_that_exits_cleanly_and_changes_nothing_is_not_called_updated() {
    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(standalone_codex_world());
    lock(&world.after_update).clear();
    let updates = Updates::new(world.clone());
    updates.seed(vec![codex_harness()]);
    updates.check_seeded(root.path(), 1).await;
    let failed = updates
        .update(root.path(), "codex-acp", true)
        .await
        .unwrap();
    assert!(world.ran().contains(&format!("{CODEX_LINK} update")));
    assert_eq!(failed.state, HarnessUpdateState::Failed);
    assert_eq!(
        failed.detail.as_deref(),
        Some("Updating Codex changed nothing: it is still 0.172.0.")
    );
}

/// A Codex older than its `update` (before 0.126) reads the word as a
/// prompt, finds no terminal and exits 1: a failure, said as one.
#[tokio::test]
async fn a_codex_too_old_to_update_itself_fails_and_says_why() {
    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(standalone_codex_world().says(
        &format!("{CODEX_LINK} update"),
        Err("Error: stdin is not a terminal"),
    ));
    lock(&world.after_update).clear();
    let updates = Updates::new(world.clone());
    updates.seed(vec![codex_harness()]);
    updates.check_seeded(root.path(), 1).await;
    let failed = updates
        .update(root.path(), "codex-acp", true)
        .await
        .unwrap();
    assert_eq!(failed.state, HarnessUpdateState::Failed);
    assert_eq!(
        failed.detail.as_deref(),
        Some("Updating Codex failed: Error: stdin is not a terminal.")
    );
}

/// A CLI that is behind with no way to update it here is updated outside
/// Hotline: no Update, even beside an adapter Update could fetch, and an
/// update asked for anyway is refused rather than run to "changed nothing".
#[tokio::test]
async fn a_cli_behind_with_no_way_to_update_it_here_offers_no_update() {
    let folded = fold(&[
        part(Kind::Cli, Some("0.9.0"), Some("0.10.0"), false),
        part(Kind::Adapter, Some("1.11.0"), Some("1.12.0"), true),
    ]);
    assert_eq!(folded.state, HarnessUpdateState::Available);
    assert_eq!(folded.latest.as_deref(), Some("0.10.0"));
    assert!(!folded.can_update);

    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(
        Scripted::new()
            .found("gemini", "/usr/local/bin/gemini")
            .found("npm", "/usr/bin/npm")
            .says("/usr/local/bin/gemini --version", Ok("0.9.0"))
            .says("/usr/bin/npm view @google/gemini-cli version", Ok("0.10.0")),
    );
    let updates = Updates::new(world.clone());
    updates.seed(vec![harness_for_tests("gemini", Some("gemini"), None)]);
    let checked = updates.check_seeded(root.path(), 1).await;
    assert_eq!(checked.harnesses[0].state, HarnessUpdateState::Available);
    assert_eq!(checked.harnesses[0].latest.as_deref(), Some("0.10.0"));
    assert!(!checked.harnesses[0].can_update);
    assert_eq!(
        updates
            .update(root.path(), "gemini", true)
            .await
            .unwrap_err(),
        "gemini has nothing to update."
    );
}

// -- Windows: a file in use, and winget without its link ------------------------

const IN_USE_REASON: &str = "claude-acp is in use and could not be replaced. Stop the teammates on it and close anything else running it, then update again.";

#[test]
fn a_file_in_use_is_known_by_windows_winget_s_and_npm_s_words() {
    for said in [
        "0x80070005 : Access is denied.",
        "The process cannot access the file because it is being used by another process.",
        "Application is currently running. Exit the application then try again.",
        "winget.exe exited with exit code: 0x8A150103",
        "EBUSY: resource busy or locked, rename 'C:\\nodejs\\node_modules\\x'",
    ] {
        assert!(in_use(said), "{said}");
    }
    for said in [
        "No package found matching input criteria.",
        "EACCES: permission denied, rename '/opt/node/lib/node_modules/@anthropic-ai'",
        "winget.exe did not finish in time",
    ] {
        assert!(!in_use(said), "{said}");
    }
}

/// A desk helper that runs the CLI for a moment holds its file: the step is
/// tried again a few seconds later, and the second try replaces it.
#[tokio::test]
async fn on_windows_a_cli_in_use_for_a_moment_is_tried_again_and_updated() {
    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(
        winget_world()
            .locking()
            .says_in_turn(WINGET_UPGRADE, &[Err("0x80070005 : Access is denied.")]),
    );
    let updates = Updates::new(world.clone());
    updates.seed(vec![harness_for_tests("claude-acp", Some("claude"), None)]);
    updates.check_seeded(root.path(), 1).await;
    let done = updates
        .update(root.path(), "claude-acp", true)
        .await
        .unwrap();
    let upgrades = world
        .ran()
        .iter()
        .filter(|line| *line == WINGET_UPGRADE)
        .count();
    assert_eq!(upgrades, 2, "{:?}", world.ran());
    assert_eq!(world.waits(), [IN_USE_WAIT]);
    assert_eq!(done.state, HarnessUpdateState::Updated);
    assert_eq!(done.version.as_deref(), Some("2.1.333"));
}

/// Still in use after three tries: the person is told what to do, in a
/// sentence, and can press Update again.
#[tokio::test]
async fn on_windows_a_cli_in_use_three_times_says_what_to_do() {
    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(winget_world().locking().says(
        WINGET_UPGRADE,
        Err("The process cannot access the file because it is being used by another process."),
    ));
    lock(&world.after_update).clear();
    let updates = Updates::new(world.clone());
    updates.seed(vec![harness_for_tests("claude-acp", Some("claude"), None)]);
    updates.check_seeded(root.path(), 1).await;
    let failed = updates
        .update(root.path(), "claude-acp", true)
        .await
        .unwrap();
    let upgrades = world
        .ran()
        .iter()
        .filter(|line| *line == WINGET_UPGRADE)
        .count();
    assert_eq!(upgrades, IN_USE_TRIES);
    assert_eq!(world.waits(), [IN_USE_WAIT, IN_USE_WAIT]);
    assert_eq!(failed.state, HarnessUpdateState::Failed);
    assert_eq!(failed.detail.as_deref(), Some(IN_USE_REASON));
    assert!(failed.can_update);
}

/// Any other failure is said as it was, at once: only a file in use is
/// waited on.
#[tokio::test]
async fn on_windows_a_failure_that_is_not_a_file_in_use_is_not_tried_again() {
    let root = tempfile::tempdir().unwrap();
    let world = Arc::new(
        winget_world()
            .locking()
            .says(WINGET_UPGRADE, Err("No applicable update found.")),
    );
    lock(&world.after_update).clear();
    let updates = Updates::new(world.clone());
    updates.seed(vec![harness_for_tests("claude-acp", Some("claude"), None)]);
    updates.check_seeded(root.path(), 1).await;
    let failed = updates
        .update(root.path(), "claude-acp", true)
        .await
        .unwrap();
    assert_eq!(
        world
            .ran()
            .iter()
            .filter(|line| *line == WINGET_UPGRADE)
            .count(),
        1
    );
    assert_eq!(world.waits(), Vec::<Duration>::new());
    assert_eq!(
        failed.detail.as_deref(),
        Some("Updating claude-acp failed: No applicable update found.")
    );
}

/// winget's link is not on PATH, and the program is in its packages folder:
/// the CLI is found there, read and updated by winget.
#[tokio::test]
async fn a_winget_install_whose_link_is_missing_is_found_in_its_packages() {
    let program = "/Users/me/AppData/Local/Microsoft/WinGet/Packages/Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb3d8bbwe/claude.exe";
    let world = Scripted::new()
        .in_winget("claude", program)
        .found("winget", "/Windows/winget.exe")
        .says(&format!("{program} --version"), Ok("2.1.318 (Claude Code)"))
        .says(
            WINGET_SHOW,
            Ok("Found Claude Code [Anthropic.ClaudeCode]\nVersion\n-------\n2.1.333\n"),
        );
    let part = cli_part(&world, "claude").await;
    assert_eq!(part.installed.as_deref(), Some("2.1.318"));
    assert_eq!(part.latest.as_deref(), Some("2.1.333"));
    assert!(part.behind);
    let Some(Step::Run { program, args }) = &part.step else {
        panic!("no step: {part:?}");
    };
    assert_eq!(line(program, args), WINGET_UPGRADE);
    // Off Windows, or with nothing there, there is no CLI.
    assert_eq!(cli_part(&Scripted::new(), "claude").await.installed, None);
}

#[test]
fn winget_s_packages_folder_answers_the_program_of_the_id_it_names() {
    let packages = tempfile::tempdir().unwrap();
    let put = |folder: &str, file: &str| {
        let dir = packages.path().join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(file), b"").unwrap();
    };
    assert_eq!(registry::winget_program_in(packages.path(), "claude"), None);
    put("Anthropic.ClaudeCode_a_first", "claude.exe");
    put("Anthropic.ClaudeCode_b_second", "claude.exe");
    put("Anthropic.ClaudeCode_zz_empty", "readme.txt");
    put("Other.ClaudeCode_x", "claude.exe");
    assert_eq!(
        registry::winget_program_in(packages.path(), "claude"),
        Some(
            packages
                .path()
                .join("Anthropic.ClaudeCode_b_second")
                .join("claude.exe")
        ),
        "without winget's own source, the last by name of those that hold it"
    );
    put(
        "Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb3d8bbwe",
        "claude.exe",
    );
    assert_eq!(
        registry::winget_program_in(packages.path(), "claude"),
        Some(
            packages
                .path()
                .join("Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb3d8bbwe")
                .join("claude.exe")
        ),
        "winget's own source first: the one `winget upgrade` replaces"
    );
    assert_eq!(
        registry::winget_program_in(packages.path(), "codex"),
        None,
        "no id is known for it"
    );
}

/// Antigravity on an `agy` it runs by path shows that `agy`'s version. The
/// person's own updates itself, so no newer one is looked for and there is
/// nothing to press; Hotline's own copy shows the newer one the vendor's
/// manifest named at the last daily check, still with nothing to press:
/// the owner sets it up again at the desk (`harness.setup`).
#[tokio::test]
async fn antigravity_on_agy_shows_that_agys_version() {
    let root = tempfile::tempdir().unwrap();
    let own = PathBuf::from("/home/ada/.local/bin/agy");
    let copy = crate::paths::managed_agents_dir(root.path())
        .join("agy")
        .join("1.5.27")
        .join("agy");
    let world = Scripted::new()
        .says("/home/ada/.local/bin/agy --version", Ok("1.5.26\n"))
        .says(&format!("{} --version", copy.display()), Ok("1.5.27\n"));
    let harness = |path: &Path, managed: bool| Harness {
        program: Some(Program {
            path: path.to_path_buf(),
            managed,
        }),
        ..harness_for_tests(super::super::antigravity::ANTIGRAVITY, None, None)
    };

    let folded = fold(&parts_of(&world, root.path(), &harness(&own, false)).await);
    assert_eq!(folded.version.as_deref(), Some("1.5.26"));
    assert_eq!(folded.latest, None);
    assert!(!folded.can_update);

    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(
        copy.parent().unwrap().parent().unwrap().join("latest.json"),
        "\"1.5.28\"",
    )
    .unwrap();
    let folded = fold(&parts_of(&world, root.path(), &harness(&copy, true)).await);
    assert_eq!(folded.version.as_deref(), Some("1.5.27"));
    assert_eq!(folded.latest.as_deref(), Some("1.5.28"));
    assert_eq!(folded.state, HarnessUpdateState::Available);
    assert!(folded.can_update, "Hotline updates what it installed");
}

/// Update on Hotline's own copy that is behind sets it up again at the
/// newer version, by `harness.setup`'s path, and only from the desk's own
/// seat: from anywhere else it is refused before anything is fetched.
#[cfg(not(windows))]
#[tokio::test]
async fn update_sets_hotlines_own_copy_up_again_from_the_desk_alone() {
    use super::super::managed::{self, AGY};
    let root = tempfile::tempdir().unwrap();
    let copies = managed::vendor_dir(root.path(), &AGY);
    let old = copies.join("1.5.27").join("agy");
    let new = copies.join("1.5.28").join("agy");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, b"old").unwrap();
    std::fs::write(copies.join("latest.json"), "\"1.5.28\"").unwrap();
    let world = Scripted::new()
        .says(&format!("{} --version", old.display()), Ok("1.5.27\n"))
        .says(&format!("{} --version", new.display()), Ok("1.5.28\n"));
    let here = managed::platform(&AGY).unwrap();
    let reach = Arc::new(managed::tests::publishing(
        here, "1.5.28", b"new", b"new", "1.5.28",
    ));
    let updates = Updates::new(Arc::new(world));
    updates.setups().use_reach(reach.clone());
    updates.seed(vec![Harness {
        program: Some(Program {
            path: old.clone(),
            managed: true,
        }),
        ..harness_for_tests(AGY.backend_id, None, None)
    }]);
    let view = updates.check_seeded(root.path(), 1).await;
    assert!(view.harnesses[0].can_update, "{view:?}");

    assert_eq!(
        updates
            .update(root.path(), AGY.backend_id, false)
            .await
            .unwrap_err(),
        SET_UP_AT_THE_DESK
    );
    assert!(
        reach.asked().is_empty(),
        "nothing fetched away from the desk"
    );

    let done = updates
        .update(root.path(), AGY.backend_id, true)
        .await
        .unwrap();
    assert_eq!(done.state, HarnessUpdateState::Updated, "{done:?}");
    assert_eq!(done.version.as_deref(), Some("1.5.28"));
    assert_eq!(std::fs::read(&new).unwrap(), b"new");
}
