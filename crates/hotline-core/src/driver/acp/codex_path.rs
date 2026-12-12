//! Which Codex a Codex teammate's adapter runs.
//!
//! `codex-acp` ships with a Codex of its own (its npm dependency
//! `@openai/codex`) and runs that one unless `CODEX_PATH` names another.
//! Hotline reads Codex's model list from the Codex installed on the desk
//! (`plan/codex_server.rs`), which the person keeps current. When that one
//! is newer, the picker offers models the adapter's own Codex does not know:
//! on 2026-12-11 gpt-6.3-astra was listed by the installed 0.177.3 and not by
//! the 0.176.1 inside codex-acp 2.14.0, whose sessions gave it no effort
//! levels and left it out of a running teammate's list. So a Codex teammate
//! runs on the installed Codex when it is newer than its adapter's, and on
//! the adapter's own otherwise: never on an older Codex than the adapter
//! was built with.
//!
//! The adapter's Codex is found as the adapter finds it, by resolving
//! `@openai/codex/bin/codex.js` from the adapter's own folder in npx's cache,
//! with `npx --offline` so nothing is downloaded. That costs a process, so
//! it is done once per adapter version, behind a start, and only once the
//! adapter has started here before (its package is in the cache): what it
//! found is kept as the path of that Codex's `package.json`
//! ([`paths::codex_bundled_path`]), whose version each start reads afresh.
//! A start that finds nothing kept, or cannot read either version in time,
//! runs the adapter on its own Codex, as before.

use super::plan::child::Run;
use super::registry::{self, Launch};
use crate::paths;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// The variable the adapter reads the Codex to run from.
pub(crate) const CODEX_PATH: &str = "CODEX_PATH";

/// The adapter's npm package, without its version.
const ADAPTER: &str = "@agentclientprotocol/codex-acp";

/// How long `codex --version` may take.
const VERSION_BOUND: Duration = Duration::from_secs(3);

/// The most `codex --version` may say: one line.
const VERSION_MOST: usize = 4 * 1024;

/// How long an installed Codex's version is trusted for the same file. A
/// shim whose own file does not change when the Codex behind it does is
/// asked again after this.
const INSTALLED_KEPT: Duration = Duration::from_mins(10);

/// How long `npx` may take to say where the adapter's Codex is, behind a
/// start. It reads only its cache, so this is generous for a slow disk, not
/// a download.
const LOCATE_BOUND: Duration = Duration::from_secs(30);

/// How long a start waits on `npx` to say where the adapter's Codex is,
/// when nothing is kept yet for an adapter that has started here before
/// (its package is in npx's cache: 0.2 s on a Mac, 2026-12-11). One that
/// takes longer is ended and the start runs on the adapter's own Codex.
const LOCATE_INLINE_BOUND: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(3)
};

/// How long after one try at locating an adapter's Codex the next may run,
/// so a desk where it cannot be found does not run `npx` on every start.
const LOCATE_AGAIN_AFTER: Duration = Duration::from_mins(10);

/// The most a Codex `package.json` read for its version may hold.
const PACKAGE_MOST: u64 = 64 * 1024;

/// What `node` runs inside `npx -p <adapter>` to say where the adapter's
/// Codex is: the adapter's folder is found beside the `.bin` npx put first on
/// PATH, checked to be the version asked for, and `@openai/codex/bin/codex.js`
/// resolved from it as the adapter resolves it. It prints that package's
/// `package.json`, and exits 1 having printed nothing otherwise. Written
/// without double quotes or `!`, `|`, `&`, `%`, `^`, `<` and `>`, so no shell
/// npm runs it through reads any of it.
const LOCATE_SCRIPT: &str = "const p=require('path'),f=require('fs'),m=require('module');\
const [n,v]=process.argv.slice(1);\
for(const d of (process.env.PATH??'').split(p.delimiter)){if(p.basename(d)=='.bin'){try{\
const o=p.join(d,'..',n,'package.json');\
if(JSON.parse(f.readFileSync(o,'utf8')).version==v){\
const b=m.createRequire(o).resolve('@openai/codex/bin/codex.js');\
console.log(p.join(p.dirname(b),'..','package.json'));process.exit(0)}}catch(e){}}}\
process.exit(1)";

/// Each installed Codex asked for its version: the file, its stamp, when it
/// was asked, and what it said.
type Asked = (PathBuf, Option<(SystemTime, u64)>, Instant, Option<String>);
static INSTALLED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());

/// When each room last tried to locate each adapter's Codex.
static LOCATING: Mutex<Vec<(PathBuf, String, Instant)>> = Mutex::new(Vec::new());

/// The launch a Codex teammate's session, look or sign-in starts with: the adapter told to
/// run the Codex on PATH when that is newer than its own, and the pairing
/// it was told to run, so a start that fails on it can fall back
/// ([`start_falling_back`]). Any other launch is returned as it came, as is
/// one whose environment, or the desk's own, already names a Codex, and one
/// whose pairing has failed before.
pub(crate) async fn paired_launch_for(
    root: &Path,
    backend_id: &str,
    launch: Launch,
) -> (Launch, Option<Pairing>) {
    if backend_id != super::plan::CODEX {
        return (launch, None);
    }
    // A test never runs, nor points an adapter at, the Codex of the machine
    // it runs on; it calls `launch_with` with one of its own.
    let codex = if cfg!(any(test, feature = "test-support")) {
        None
    } else {
        registry::which("codex").and_then(|found| std::path::absolute(found).ok())
    };
    let inherited = std::env::var_os(CODEX_PATH).is_some();
    launch_with(root, backend_id, launch, codex.as_deref(), inherited).await
}

/// An adapter and the installed Codex it was told to run: the adapter's
/// package and what that Codex said its version was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pairing {
    package: String,
    installed: String,
}

impl Pairing {
    /// A pairing as [`paired_launch_for`] would make it, for a test.
    #[cfg(test)]
    pub(crate) fn for_tests(package: &str, installed: &str) -> Self {
        Self {
            package: package.to_string(),
            installed: installed.to_string(),
        }
    }

    /// Whether a start, look or sign-in has failed on this pairing.
    #[cfg(test)]
    pub(crate) fn failed_before(&self) -> bool {
        FAILED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(self)
    }
}

/// The pairings a start failed on in this process, which are not tried
/// again until the desk restarts or either side changes version.
static FAILED: Mutex<Vec<Pairing>> = Mutex::new(Vec::new());

/// [`paired_launch_for`] with the installed Codex already looked up, and
/// whether the desk's own environment names one.
async fn launch_with(
    root: &Path,
    backend_id: &str,
    launch: Launch,
    codex: Option<&Path>,
    inherited: bool,
) -> (Launch, Option<Pairing>) {
    if backend_id != super::plan::CODEX
        || inherited
        || launch.env.iter().any(|(name, _)| name == CODEX_PATH)
    {
        return (launch, None);
    }
    let (Some(codex), Some(package)) = (codex, adapter_package(&launch)) else {
        return (launch, None);
    };
    // Located only once the package is in npx's cache: a first start may
    // be downloading it, and two installs of one package race. An adapter
    // that has started here is located now, so this start already runs the
    // newer Codex; a first start's own success locates it for the next
    // ([`after_start`]).
    if bundled_version(root, &package).is_none()
        && registry::started_before(root, &launch)
        && claim_locate(root, &package)
        && !locate(
            root,
            Path::new(&launch.command),
            &launch.env,
            &package,
            LOCATE_INLINE_BOUND,
        )
        .await
    {
        eprintln!("[acp] the Codex inside {package} could not be located in time; it runs its own");
    }
    let Some(bundled) = bundled_version(root, &package) else {
        return (launch, None);
    };
    let Some(installed) = installed_version(codex).await else {
        return (launch, None);
    };
    let pairing = Pairing { package, installed };
    if FAILED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&pairing)
    {
        return (launch, None);
    }
    let launch = choose(launch, codex, Some(&pairing.installed), Some(&bundled));
    let paired = launch.env.iter().any(|(name, _)| name == CODEX_PATH);
    (launch, paired.then_some(pairing))
}

/// Starts with `launch` by `attempt`, and when that start `failed` and the
/// launch carried `pairing`, remembers the pairing as one that does not
/// start, says so on stderr, and starts once more on the adapter's own
/// Codex, after `again` has cleaned up the first try and said a second may
/// run. The launch the start ended on, and how it ended.
pub(crate) async fn start_falling_back<R, Fut>(
    launch: Launch,
    pairing: Option<Pairing>,
    mut attempt: impl FnMut(Launch) -> Fut,
    failed: impl Fn(&R) -> bool,
    again: impl FnOnce() -> bool,
) -> (Launch, R)
where
    Fut: std::future::Future<Output = R>,
{
    let first = attempt(launch.clone()).await;
    let Some(pairing) = pairing.filter(|_| failed(&first)) else {
        return (launch, first);
    };
    if !again() {
        return (launch, first);
    }
    let bundled = fall_back(&pairing, launch);
    let second = attempt(bundled.clone()).await;
    (bundled, second)
}

/// Records `pairing` as one that does not start and gives `launch` back
/// without the `CODEX_PATH` Hotline added, which leaves the adapter on its
/// own Codex.
fn fall_back(pairing: &Pairing, mut launch: Launch) -> Launch {
    remember_failed(pairing);
    eprintln!(
        "[acp] {} did not start on the installed Codex ({}); starting it on its own Codex",
        pairing.package, pairing.installed
    );
    launch.env.retain(|(name, _)| name != CODEX_PATH);
    launch
}

/// A look or a sign-in's child failed on `pairing` once spoken to: no start,
/// look or sign-in after it runs that pairing, and stderr says so once.
pub(crate) fn failed_outside_a_session(pairing: &Pairing) {
    if remember_failed(pairing) {
        eprintln!(
            "[acp] a look at {} failed on the installed Codex ({}); it runs its own Codex from now",
            pairing.package, pairing.installed
        );
    }
}

/// Records `pairing` as one that does not start. Whether it was new.
fn remember_failed(pairing: &Pairing) -> bool {
    let mut failed = FAILED.lock().unwrap_or_else(PoisonError::into_inner);
    let new = !failed.contains(pairing);
    if new {
        failed.push(pairing.clone());
    }
    new
}

/// The launch with `CODEX_PATH` set to `codex` when `installed` is a newer
/// release than `bundled`. An equal one is not set: it gains nothing, and
/// leaves the adapter as it ships. Either unread is not set.
fn choose(
    mut launch: Launch,
    codex: &Path,
    installed: Option<&str>,
    bundled: Option<&str>,
) -> Launch {
    let newer = matches!(
        (installed.and_then(release), bundled.and_then(release)),
        (Some(installed), Some(bundled)) if installed > bundled
    );
    if newer {
        launch
            .env
            .push((CODEX_PATH.to_string(), codex.to_string_lossy().into_owned()));
    }
    launch
}

/// The adapter package this launch runs through `npx`, as `name@version`.
fn adapter_package(launch: &Launch) -> Option<String> {
    let runner = Path::new(&launch.command).file_stem()?;
    if runner != "npx" {
        return None;
    }
    launch
        .args
        .iter()
        .find(|arg| registry::npm_pin(arg).is_some_and(|(name, _)| name == ADAPTER))
        .cloned()
}

/// `major.minor.patch` out of a version or `codex --version`'s line
/// (`codex-cli 0.159.0`), a pre-release suffix dropped.
pub(crate) fn release(line: &str) -> Option<(u64, u64, u64)> {
    let word = line.split_whitespace().last()?.trim_start_matches('v');
    let core = word.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    let found = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(found)
}

/// What `codex --version` says, asked again when the file changes or
/// [`INSTALLED_KEPT`] has passed. None when it did not answer, in time, with
/// a success.
pub(crate) async fn installed_version(codex: &Path) -> Option<String> {
    let stamp = std::fs::metadata(codex)
        .ok()
        .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
    {
        let asked = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, _, _, version)) = asked.iter().find(|(path, at, when, _)| {
            path == codex && *at == stamp && stamp.is_some() && when.elapsed() < INSTALLED_KEPT
        }) {
            return version.clone();
        }
    }
    let version = ask_version(codex).await;
    let mut asked = INSTALLED.lock().unwrap_or_else(PoisonError::into_inner);
    asked.retain(|(path, _, _, _)| path != codex);
    asked.push((codex.to_path_buf(), stamp, Instant::now(), version.clone()));
    version
}

/// `codex --version`, with no stdin, in its own group, killed when it has
/// not answered in [`VERSION_BOUND`].
async fn ask_version(codex: &Path) -> Option<String> {
    let cwd = std::env::temp_dir();
    let run = Run {
        args: &["--version"],
        env: &[],
        extra: &[],
        remove: &[],
        cwd: &cwd,
        bound: VERSION_BOUND,
        most: VERSION_MOST,
        keep_stderr: false,
    };
    let ran = run.run(codex).await.ok()?;
    ran.success
        .then(|| String::from_utf8_lossy(&ran.stdout).trim().to_string())
        .filter(|said| !said.is_empty())
}

/// The version of the Codex the adapter `package` ships, read now from the
/// `package.json` located for it. None when none was located or the file is
/// gone, unreadable or not Codex's.
fn bundled_version(root: &Path, package: &str) -> Option<String> {
    version_of(read_located(root).get(package)?)
}

/// Whether `file` is a path a located Codex may be read from: absolute,
/// named `package.json`, and on this disk. The path comes from a file in the
/// desk's cache, read on every Codex start, so a share is refused by its
/// shape before anything opens it: on Windows only a drive-letter path is
/// taken, never `\\host\…` or `\\?\UNC\…`, which would open a connection
/// to a host of the writer's choosing; anywhere, a path opening with two
/// slashes of either kind is refused.
fn local_path(file: &Path) -> bool {
    local_shape(&file.to_string_lossy(), cfg!(windows))
        && file.is_absolute()
        && file.file_name().is_some_and(|name| name == "package.json")
}

/// [`local_path`]'s test of a path's text alone, as on Windows or not: no
/// two slashes of either kind first, and on Windows a drive letter first.
fn local_shape(text: &str, windows: bool) -> bool {
    let bytes = text.as_bytes();
    let slash = |byte: u8| matches!(byte, b'\\' | b'/');
    if bytes.len() >= 2 && slash(bytes[0]) && slash(bytes[1]) {
        return false;
    }
    !windows
        || (bytes.len() > 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && slash(bytes[2]))
}

/// The `version` of a Codex `package.json`, checked to be `@openai/codex`'s.
/// Only a regular file is read: a FIFO would hold the start that reads it
/// for good, and a device or a folder is no answer. On Unix it is opened
/// without waiting and checked again once open, so one swapped in between
/// the two looks is still refused.
fn version_of(file: &Path) -> Option<String> {
    use std::io::Read;
    if !local_path(file) || !std::fs::metadata(file).ok()?.is_file() {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let opened = options.open(file).ok()?;
    if !opened.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    opened.take(PACKAGE_MOST + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > PACKAGE_MOST {
        return None;
    }
    let package: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    if package.get("name")?.as_str()? != "@openai/codex" {
        return None;
    }
    let version = package.get("version")?.as_str()?;
    release(version).map(|_| version.to_string())
}

fn read_located(root: &Path) -> BTreeMap<String, PathBuf> {
    std::fs::read(paths::codex_bundled_path(root))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn keep_located(root: &Path, package: &str, file: &Path) {
    let mut located = read_located(root);
    located.insert(package.to_string(), file.to_path_buf());
    let path = paths::codex_bundled_path(root);
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, serde_json::to_vec(&located).unwrap_or_default()));
    if let Err(error) = written {
        eprintln!("[acp] {} could not be written: {error}", path.display());
    }
}

/// After a start of `launch` that answered: when nothing is kept yet for
/// its adapter, the adapter's Codex is located behind it, so the next start
/// runs the newer Codex. A first start's package is in npx's cache by now.
pub(crate) fn after_start(root: &Path, backend_id: &str, launch: &Launch) {
    if backend_id != super::plan::CODEX {
        return;
    }
    let Some(package) = adapter_package(launch) else {
        return;
    };
    if bundled_version(root, &package).is_none() {
        locate_in_background(root, launch, package);
    }
}

/// Whether this room may try to locate this adapter's Codex now, and if
/// so, that it has: at most once in [`LOCATE_AGAIN_AFTER`], so a desk where
/// it cannot be found does not run `npx` on every start. The lock is held
/// only to look and mark, never across the run.
fn claim_locate(root: &Path, package: &str) -> bool {
    let mut tried = LOCATING.lock().unwrap_or_else(PoisonError::into_inner);
    tried.retain(|(_, _, at)| at.elapsed() < LOCATE_AGAIN_AFTER);
    if tried
        .iter()
        .any(|(room, known, _)| room == root && known == package)
    {
        return false;
    }
    tried.push((root.to_path_buf(), package.to_string(), Instant::now()));
    true
}

/// Locates the adapter's Codex behind a start, when [`claim_locate`] lets.
fn locate_in_background(root: &Path, launch: &Launch, package: String) {
    if !claim_locate(root, &package) {
        return;
    }
    let root = root.to_path_buf();
    let npx = PathBuf::from(&launch.command);
    let env = launch.env.clone();
    tokio::spawn(async move {
        if !locate(&root, &npx, &env, &package, LOCATE_BOUND).await {
            eprintln!("[acp] the Codex inside {package} could not be located; it runs its own");
        }
    });
}

/// Asks `npx`, from its cache alone, where the adapter `package`'s Codex is,
/// and keeps the answer when it names a Codex `package.json`. Whether it did.
async fn locate(
    root: &Path,
    npx: &Path,
    env: &[(String, String)],
    package: &str,
    bound: Duration,
) -> bool {
    let Some((name, version)) = registry::npm_pin(package) else {
        return false;
    };
    let cwd = paths::acp_look_dir(root, super::plan::CODEX);
    let run = Run {
        args: &[
            "--offline",
            "-y",
            "-p",
            package,
            "node",
            "-e",
            LOCATE_SCRIPT,
            name,
            version,
        ],
        env,
        extra: &[],
        remove: &[],
        cwd: &cwd,
        bound,
        most: VERSION_MOST,
        keep_stderr: false,
    };
    let Ok(ran) = run.run(npx).await else {
        return false;
    };
    let said = String::from_utf8_lossy(&ran.stdout);
    let file = PathBuf::from(said.trim());
    if !ran.success || said.trim().lines().count() != 1 || version_of(&file).is_none() {
        return false;
    }
    keep_located(root, package, &file);
    true
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const PACKAGE: &str = "@agentclientprotocol/codex-acp@2.14.0";

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "hotline-codex-path-{name}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn script(path: &Path, body: &str) -> PathBuf {
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_path_buf()
    }

    /// A Codex on PATH that says it is `version`.
    fn installed(root: &Path, version: &str) -> PathBuf {
        script(&root.join("codex"), &format!("echo 'codex-cli {version}'"))
    }

    /// The adapter's own Codex at `version`, located for [`PACKAGE`].
    fn bundled(root: &Path, version: &str) -> PathBuf {
        let folder = root.join("npx/node_modules/@openai/codex");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("package.json");
        std::fs::write(
            &file,
            serde_json::json!({"name": "@openai/codex", "version": version}).to_string(),
        )
        .unwrap();
        keep_located(root, PACKAGE, &file);
        file
    }

    fn adapter() -> Launch {
        Launch {
            command: "/usr/local/bin/npx".into(),
            args: vec!["-y".into(), PACKAGE.into()],
            env: Vec::new(),
        }
    }

    fn named(launch: &Launch) -> Option<&str> {
        launch
            .env
            .iter()
            .find(|(name, _)| name == CODEX_PATH)
            .map(|(_, value)| value.as_str())
    }

    async fn started(root: &Path, codex: Option<&Path>) -> Launch {
        launch_with(root, "codex-acp", adapter(), codex, false)
            .await
            .0
    }

    #[tokio::test]
    async fn a_codex_newer_than_the_adapters_own_serves_a_codex_teammate() {
        let root = scratch("newer");
        let codex = installed(&root, "0.177.3");
        bundled(&root, "0.176.1");
        let launch = started(&root, Some(&codex)).await;
        assert_eq!(named(&launch), Some(codex.to_str().unwrap()));
        assert_eq!(launch.args, adapter().args);
        assert_eq!(
            launch.line(),
            adapter().line(),
            "the started key is unchanged"
        );
    }

    /// Equal is left to the adapter: the same release gains nothing.
    #[tokio::test]
    async fn a_codex_as_new_as_the_adapters_own_leaves_the_adapter_on_its_own() {
        let root = scratch("equal");
        let codex = installed(&root, "0.176.1");
        bundled(&root, "0.176.1");
        assert_eq!(named(&started(&root, Some(&codex)).await), None);
    }

    #[tokio::test]
    async fn a_codex_older_than_the_adapters_own_is_never_used() {
        let root = scratch("older");
        let codex = installed(&root, "0.175.9");
        bundled(&root, "0.176.1");
        assert_eq!(named(&started(&root, Some(&codex)).await), None);
        let prerelease = installed(&scratch("older-pre"), "0.176.1-alpha.2");
        assert_eq!(named(&started(&root, Some(&prerelease)).await), None);
    }

    #[tokio::test]
    async fn with_no_codex_installed_the_adapter_runs_its_own() {
        let root = scratch("none");
        bundled(&root, "0.176.1");
        assert_eq!(started(&root, None).await, adapter());
    }

    #[tokio::test]
    async fn a_launch_that_already_names_a_codex_is_left_alone() {
        let root = scratch("named");
        let codex = installed(&root, "0.177.3");
        bundled(&root, "0.176.1");
        let mut own = adapter();
        own.env.push((CODEX_PATH.into(), "/opt/codex".into()));
        let (launch, pairing) =
            launch_with(&root, "codex-acp", own.clone(), Some(&codex), false).await;
        assert_eq!((launch, pairing), (own, None));
        // Named in the desk's own environment, which the adapter inherits.
        let inherited = launch_with(&root, "codex-acp", adapter(), Some(&codex), true).await;
        assert_eq!(inherited, (adapter(), None));
    }

    #[tokio::test]
    async fn only_a_codex_teammate_is_pointed_at_the_installed_codex() {
        let root = scratch("others");
        let codex = installed(&root, "0.177.3");
        bundled(&root, "0.176.1");
        for backend in ["claude-acp", "gemini", "grok-build", "muse-acp"] {
            let (launch, _) = launch_with(&root, backend, adapter(), Some(&codex), false).await;
            assert_eq!(named(&launch), None, "{backend}");
            assert_eq!(
                paired_launch_for(&root, backend, adapter()).await,
                (adapter(), None)
            );
        }
        // A codex-acp launch that is not the adapter through npx.
        let mut other = adapter();
        other.command = "/opt/codex-acp".into();
        other.args.clear();
        let (launch, _) = launch_with(&root, "codex-acp", other.clone(), Some(&codex), false).await;
        assert_eq!(launch, other);
    }

    #[tokio::test]
    async fn a_version_that_cannot_be_read_leaves_the_adapter_on_its_own() {
        let root = scratch("unread");
        bundled(&root, "0.176.1");
        let garbled = script(&root.join("garbled"), "echo 'codex-cli soon'");
        assert_eq!(named(&started(&root, Some(&garbled)).await), None);
        let failing = script(&root.join("failing"), "echo 'codex-cli 0.177.3'; exit 1");
        assert_eq!(named(&started(&root, Some(&failing)).await), None);

        // The adapter's own Codex unread: never located, or gone since.
        let root = scratch("unlocated");
        let codex = installed(&root, "0.177.3");
        assert_eq!(named(&started(&root, Some(&codex)).await), None);
        let file = bundled(&root, "0.176.1");
        assert!(named(&started(&root, Some(&codex)).await).is_some());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(named(&started(&root, Some(&codex)).await), None);
        std::fs::write(&file, r#"{"name": "left-pad", "version": "0.1.0"}"#).unwrap();
        assert_eq!(named(&started(&root, Some(&codex)).await), None);
    }

    /// `npx` is asked, offline, from the look folder, with the adapter's
    /// launch environment, and a `package.json` of Codex's it names is kept
    /// for the adapter version. An answer that is not one is not kept.
    #[tokio::test]
    async fn the_adapters_codex_is_located_by_npx_offline_and_kept() {
        let root = scratch("locate");
        let folder = root.join("tree/node_modules/@openai/codex");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("package.json");
        std::fs::write(&file, r#"{"name": "@openai/codex", "version": "0.176.1"}"#).unwrap();
        let heard = root.join("heard");
        let npx = script(
            &root.join("npx"),
            &format!(
                "printf '%s\\n' \"$@\" > '{}'\nprintf '%s\\n' \"$NPM_CONFIG_REGISTRY\" >> '{}'\necho '{}'",
                heard.display(),
                heard.display(),
                file.display()
            ),
        );
        let env = [(
            "NPM_CONFIG_REGISTRY".to_string(),
            "https://registry.example".to_string(),
        )];
        assert!(locate(&root, &npx, &env, PACKAGE, LOCATE_BOUND).await);
        assert_eq!(bundled_version(&root, PACKAGE).as_deref(), Some("0.176.1"));
        let heard = std::fs::read_to_string(&heard).unwrap();
        let args: Vec<&str> = heard.lines().collect();
        assert_eq!(&args[..5], ["--offline", "-y", "-p", PACKAGE, "node"]);
        assert_eq!(&args[7..], [ADAPTER, "2.14.0", "https://registry.example"]);

        let root = scratch("locate-wrong");
        for answer in [
            "echo",
            "echo relative/package.json",
            "echo /nowhere/package.json",
        ] {
            let npx = script(&root.join("npx"), answer);
            assert!(
                !locate(&root, &npx, &[], PACKAGE, LOCATE_BOUND).await,
                "{answer}"
            );
        }
        let npx = script(
            &root.join("npx"),
            &format!("echo '{}'; exit 1", file.display()),
        );
        assert!(!locate(&root, &npx, &[], PACKAGE, LOCATE_BOUND).await);
        assert_eq!(bundled_version(&root, PACKAGE), None);
    }

    /// The adapter's own Codex at `version` in a fake npx tree, not kept.
    fn unkept(root: &Path, version: &str) -> PathBuf {
        let folder = root.join("tree/node_modules/@openai/codex");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("package.json");
        std::fs::write(
            &file,
            serde_json::json!({"name": "@openai/codex", "version": version}).to_string(),
        )
        .unwrap();
        file
    }

    /// The adapter run through a fake `npx` that does `body`, and the file
    /// each of its runs is noted in.
    fn through_npx(root: &Path, body: &str) -> (Launch, PathBuf) {
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let runs = root.join("npx-runs");
        let npx = script(
            &bin.join("npx"),
            &format!("echo run >> '{}'\n{body}", runs.display()),
        );
        let launch = Launch {
            command: npx.to_string_lossy().into_owned(),
            args: vec!["-y".into(), PACKAGE.into()],
            env: Vec::new(),
        };
        (launch, runs)
    }

    fn runs(file: &Path) -> usize {
        std::fs::read_to_string(file).map_or(0, |runs| runs.lines().count())
    }

    /// An adapter that has started here, with nothing kept for it yet (a
    /// desk just updated), is located before its start, which then runs the
    /// newer installed Codex.
    #[tokio::test]
    async fn an_adapter_started_before_is_located_before_its_start() {
        let root = scratch("inline");
        let codex = installed(&root, "0.177.3");
        let file = unkept(&root, "0.176.1");
        let (launch, npx_runs) = through_npx(&root, &format!("echo '{}'", file.display()));
        registry::mark_started(&root, &launch, true);
        let (started, pairing) =
            launch_with(&root, "codex-acp", launch.clone(), Some(&codex), false).await;
        assert_eq!(named(&started), Some(codex.to_str().unwrap()));
        assert!(pairing.is_some());
        assert_eq!(runs(&npx_runs), 1);
        assert_eq!(bundled_version(&root, PACKAGE).as_deref(), Some("0.176.1"));
    }

    /// A locate that runs past its bound is ended, the start goes ahead on
    /// the adapter's own Codex inside the bound, and the next start does not
    /// wait on it again.
    #[tokio::test]
    async fn a_locate_past_its_bound_leaves_the_start_on_the_adapters_own_codex() {
        let root = scratch("inline-slow");
        let codex = installed(&root, "0.177.3");
        let file = unkept(&root, "0.176.1");
        let (launch, npx_runs) =
            through_npx(&root, &format!("sleep 10\necho '{}'", file.display()));
        registry::mark_started(&root, &launch, true);
        let began = Instant::now();
        let (started, _) =
            launch_with(&root, "codex-acp", launch.clone(), Some(&codex), false).await;
        let waited = began.elapsed();
        assert_eq!(named(&started), None);
        assert!(waited >= LOCATE_INLINE_BOUND, "{waited:?}");
        assert!(
            waited < LOCATE_INLINE_BOUND + Duration::from_secs(2),
            "{waited:?}"
        );
        let began = Instant::now();
        let (again, _) = launch_with(&root, "codex-acp", launch, Some(&codex), false).await;
        assert_eq!(named(&again), None);
        assert!(began.elapsed() < Duration::from_millis(500));
        assert_eq!(runs(&npx_runs), 1);
    }

    /// An adapter's first start here is not held up (its package may be
    /// downloading); once it has answered, its Codex is located behind it,
    /// and the second start runs the newer installed Codex.
    #[tokio::test]
    async fn a_first_start_is_not_held_and_locates_the_adapters_codex_once_it_answers() {
        let root = scratch("first");
        let codex = installed(&root, "0.177.3");
        let file = unkept(&root, "0.176.1");
        let (launch, npx_runs) = through_npx(&root, &format!("echo '{}'", file.display()));
        let began = Instant::now();
        let (first, _) = launch_with(&root, "codex-acp", launch.clone(), Some(&codex), false).await;
        assert!(began.elapsed() < Duration::from_millis(500));
        assert_eq!(named(&first), None);
        assert_eq!(
            runs(&npx_runs),
            0,
            "npx is not asked before the first start"
        );

        registry::mark_started(&root, &first, true);
        after_start(&root, "codex-acp", &first);
        let deadline = Instant::now() + Duration::from_secs(10);
        while bundled_version(&root, PACKAGE).is_none() {
            assert!(Instant::now() < deadline, "the locate never kept an answer");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let (second, _) = launch_with(&root, "codex-acp", launch, Some(&codex), false).await;
        assert_eq!(named(&second), Some(codex.to_str().unwrap()));
        assert_eq!(runs(&npx_runs), 1);
    }

    /// A start that fails on the installed Codex is started once more on
    /// the adapter's own, says so, and the pairing is not tried again; a
    /// start that works, or one Hotline did not pair, is started once.
    #[tokio::test]
    async fn a_pairing_that_does_not_start_falls_back_to_the_adapters_own_codex() {
        let root = scratch("fall-back");
        let codex = installed(&root, "0.177.4");
        bundled(&root, "0.176.1");
        let (launch, pairing) =
            launch_with(&root, "codex-acp", adapter(), Some(&codex), false).await;
        assert!(named(&launch).is_some());
        let pairing = pairing.expect("paired");

        let tried = std::cell::RefCell::new(Vec::new());
        let attempt = |launch: Launch| {
            tried.borrow_mut().push(named(&launch).map(str::to_string));
            let works = named(&launch).is_none();
            async move { works }
        };
        let (ended, worked) = start_falling_back(
            launch.clone(),
            Some(pairing.clone()),
            attempt,
            |works| !works,
            || true,
        )
        .await;
        assert!(worked);
        assert_eq!(ended, adapter());
        assert_eq!(
            tried.borrow().as_slice(),
            [Some(codex.to_string_lossy().into_owned()), None]
        );
        // The next start is on the adapter's own Codex from the outset.
        let (next, paired) = launch_with(&root, "codex-acp", adapter(), Some(&codex), false).await;
        assert_eq!((next, paired), (adapter(), None));

        // Nothing failed, or nothing Hotline paired: one start.
        tried.borrow_mut().clear();
        let (_, worked) =
            start_falling_back(adapter(), None, attempt, |works| !works, || true).await;
        assert!(worked);
        assert_eq!(tried.borrow().len(), 1);
        // The first try could not be cleaned up: no second.
        tried.borrow_mut().clear();
        let (ended, worked) = start_falling_back(
            launch.clone(),
            Some(pairing),
            attempt,
            |works| !works,
            || false,
        )
        .await;
        assert!(!worked);
        assert_eq!(ended, launch);
        assert_eq!(tried.borrow().len(), 1);
    }

    /// What the cache names is read only as a regular file: a FIFO is
    /// refused at once rather than held open on, and so is a folder.
    #[test]
    fn only_a_regular_file_is_read_for_the_adapters_codex() {
        let root = scratch("not-a-file");
        let fifo_dir = root.join("fifo");
        std::fs::create_dir_all(&fifo_dir).unwrap();
        let fifo = fifo_dir.join("package.json");
        let path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: `path` is a valid C string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let (done, read) = std::sync::mpsc::channel();
        let file = fifo.clone();
        std::thread::spawn(move || done.send(version_of(&file)).unwrap());
        assert_eq!(
            read.recv_timeout(Duration::from_secs(5))
                .expect("a FIFO is not waited on"),
            None
        );
        keep_located(&root, PACKAGE, &fifo);
        assert_eq!(bundled_version(&root, PACKAGE), None);

        let folder = root.join("folder/package.json");
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(version_of(&folder), None);
    }

    #[test]
    fn a_version_line_reads_as_its_release() {
        assert_eq!(release("codex-cli 0.177.3"), Some((0, 177, 3)));
        assert_eq!(release("codex-cli 9.2.0-alpha.3"), Some((9, 2, 0)));
        assert_eq!(release("0.176.1"), Some((0, 176, 1)));
        assert_eq!(release("codex-cli 1.2"), None);
        assert_eq!(release("not a version"), None);
    }
}

#[cfg(test)]
mod path_tests {
    use super::local_shape;

    /// A share is refused by the path's shape, on Windows and off it; on
    /// Windows only a drive-letter path is taken.
    #[test]
    fn a_share_is_never_a_place_the_adapters_codex_is_read_from() {
        for windows in [true, false] {
            for share in [
                r"\\host\share\package.json",
                r"\\?\UNC\host\share\package.json",
                r"\\?\C:\npm\package.json",
                "//host/share/package.json",
                r"\/host/share/package.json",
            ] {
                assert!(!local_shape(share, windows), "{share}");
            }
        }
        assert!(local_shape(r"C:\Users\a\package.json", true));
        assert!(local_shape("C:/Users/a/package.json", true));
        assert!(!local_shape("/Users/a/package.json", true));
        assert!(!local_shape(r"\Users\a\package.json", true));
        assert!(local_shape("/Users/a/package.json", false));
    }
}
