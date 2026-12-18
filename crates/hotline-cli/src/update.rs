//! The script-installed Linux server updater. No unit or room is ever written.
//! Release URLs and the installation path are intentionally not configurable.

use semver::Version;
use std::process::{Command, ExitCode};

const RELEASES: &str = "https://github.com/1broseidon/hotline/releases";
#[cfg(any(target_os = "linux", test))]
const BINARY: &str = "/usr/local/bin/hotline";
const GUIDANCE: &str = "self-update supports only the script-installed Linux server at /usr/local/bin/hotline; use your package manager or the desktop app's updater for desktop/AppImage/package installations";
type Result<T> = std::result::Result<T, String>;

#[derive(Debug, PartialEq)]
struct Options {
    check: bool,
    version: Option<Version>,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self> {
        let mut options = Self {
            check: false,
            version: None,
        };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg == "--check" && !options.check {
                options.check = true;
            } else if (arg == "--version" || arg.starts_with("--version="))
                && options.version.is_none()
            {
                let value = if arg == "--version" {
                    args.next()
                        .map(String::as_str)
                        .ok_or("--version needs X.Y.Z")?
                } else {
                    &arg["--version=".len()..]
                };
                let version = parse_version(value)?;
                if !version.pre.is_empty() || !version.build.is_empty() {
                    return Err("--version needs a stable X.Y.Z release".into());
                }
                options.version = Some(version);
            } else {
                return Err(format!(
                    "unknown or duplicate update option: {arg}\nusage: hotline update [--check] [--version X.Y.Z]"
                ));
            }
        }
        Ok(options)
    }

    #[cfg(any(target_os = "linux", test))]
    fn sudo_command(&self) -> String {
        use std::fmt::Write;
        let mut command = format!("sudo {BINARY} update");
        if let Some(version) = &self.version {
            let _ = write!(command, " --version {version}");
        }
        command
    }
}

fn parse_version(text: &str) -> Result<Version> {
    Version::parse(text).map_err(|error| format!("invalid release version {text:?}: {error}"))
}

#[expect(
    clippy::disallowed_methods,
    reason = "the CLI is a console program: what it starts shares its console"
)]
fn curl(url: &str) -> Command {
    let mut command = Command::new("curl");
    // Ignore ~/.curlrc; neither an override nor a redirect may permit HTTP.
    command.args([
        "--disable",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--tlsv1.2",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--connect-timeout",
        "15",
        "--max-time",
        "300",
        url,
    ]);
    command
}

fn output(command: &mut Command) -> Result<Vec<u8>> {
    let result = command
        .output()
        .map_err(|error| format!("could not run {}: {error}", command.get_program().display()))?;
    if !result.status.success() {
        return Err(format!(
            "{} failed ({}): {}",
            command.get_program().display(),
            result.status,
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    Ok(result.stdout)
}

fn latest() -> Result<Version> {
    #[derive(serde::Deserialize)]
    struct Manifest {
        version: String,
    }
    let bytes = output(&mut curl(&format!(
        "{RELEASES}/latest/download/latest.json"
    )))?;
    let manifest: Manifest =
        serde_json::from_slice(&bytes).map_err(|error| format!("invalid latest.json: {error}"))?;
    let version = parse_version(&manifest.version)?;
    if !version.pre.is_empty() || !version.build.is_empty() {
        return Err("latest.json does not name a stable X.Y.Z release".into());
    }
    Ok(version)
}

/// Refuses to install a release under a unit it cannot run safely, before
/// it replaces anything. `clears` is whether the release's binary carries
/// [`crate::ambient::MARK`]. A release without it is put only under a unit
/// that systemd says, as it has it loaded with its drop-ins, grants no
/// ambient capability (`ambient`; none when systemd did not say, which is
/// not taken for no grant), listens on no port below 1024 and does not run
/// `--tls letsencrypt` (in `exec`, either form of each flag): it would pass
/// such a grant on to every program teammates run, could not bind the port
/// without one, or does not know the flag. A server moving to such a
/// release moves to a port above 1023 first, on the release it has.
#[cfg(any(target_os = "linux", test))]
fn unit_allows(target: &Version, clears: bool, ambient: Option<&str>, exec: &str) -> Result<()> {
    if clears {
        return Ok(());
    }
    let first = format!(
        "Nothing changed. Stay on this version, or first move the server to a port above 1023 on this one (run the installer again with --listen IP:9443), then install {target}"
    );
    let Some(ambient) = ambient else {
        return Err(format!(
            "systemd did not say whether this server's unit grants it an ambient capability, which Hotline {target} would pass on to every program teammates run. {first}"
        ));
    };
    if !ambient.trim().is_empty() {
        return Err(format!(
            "this server's unit gives it {} as an ambient capability, and Hotline {target} would pass that on to every program teammates run; only a release that keeps it to itself may run under such a unit. {first}",
            ambient.trim()
        ));
    }
    let words: Vec<&str> = exec
        .split(" ; ")
        .find_map(|part| part.strip_prefix("argv[]="))
        .unwrap_or(exec)
        .split_whitespace()
        .collect();
    let value = |flag: &str| {
        let joined = format!("{flag}=");
        words.iter().enumerate().find_map(|(at, word)| {
            if *word == flag {
                words.get(at + 1).copied()
            } else {
                word.strip_prefix(joined.as_str())
            }
        })
    };
    if value("--tls") == Some("letsencrypt") {
        return Err(format!(
            "this server gets its own certificate from Let's Encrypt (--tls letsencrypt), which Hotline {target} cannot do. Nothing changed"
        ));
    }
    let port = value("--listen")
        .and_then(|listen| listen.rsplit_once(':'))
        .map(|(_, port)| port.parse::<u16>());
    match port {
        Some(Ok(port)) if port >= 1024 => Ok(()),
        Some(Ok(port)) => Err(format!(
            "this server listens on port {port}, below 1024, which Hotline {target} could only bind with a grant it would pass on to every program teammates run. {first}"
        )),
        _ => Err(format!(
            "this server's unit names no --listen port that can be read, so it cannot be told that Hotline {target} would not need a port below 1024. {first}"
        )),
    }
}

/// Whether the binary at `path` carries [`crate::ambient::MARK`], read in
/// pieces that overlap by the mark's length so it is found across their
/// edges.
#[cfg(any(target_os = "linux", test))]
fn carries_mark(path: &std::path::Path) -> Result<bool> {
    use std::io::Read;
    let mark = crate::ambient::MARK.as_bytes();
    let unread = |error: std::io::Error| format!("{}: {error}", path.display());
    let mut file = std::fs::File::open(path).map_err(unread)?;
    let mut buffer = vec![0u8; 1 << 16];
    let mut kept = 0;
    loop {
        let count = file.read(&mut buffer[kept..]).map_err(unread)?;
        if count == 0 {
            return Ok(false);
        }
        let filled = kept + count;
        if buffer[..filled]
            .windows(mark.len())
            .any(|window| window == mark)
        {
            return Ok(true);
        }
        kept = (mark.len() - 1).min(filled);
        buffer.copy_within(filled - kept..filled, 0);
    }
}

fn should_update(current: &Version, target: &Version, explicit: bool) -> bool {
    // Build metadata does not change precedence. An automatic update can never downgrade.
    let order = target.cmp_precedence(current);
    order.is_gt() || (explicit && order.is_lt())
}

pub fn run(args: &[String]) -> ExitCode {
    match run_inner(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("hotline update: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run_inner(args: &[String]) -> Result<()> {
    let options = Options::parse(args)?;
    #[cfg(not(target_os = "linux"))]
    if !options.check {
        return Err(format!(
            "{GUIDANCE}. On macOS or Windows, update the Hotline app instead."
        ));
    }
    #[cfg(target_os = "linux")]
    if !options.check {
        linux::validate_installation()?;
        // SAFETY: geteuid has no arguments or memory effects.
        if unsafe { libc::geteuid() } != 0 {
            return Err(format!(
                "root is required to replace the server binary. Run:\n  {}",
                options.sudo_command()
            ));
        }
        return linux::update(&options);
    }

    // Read-only, including on a developer build: no tempfiles, lock, unit calls or privilege checks.
    let current = parse_version(env!("CARGO_PKG_VERSION"))?;
    let target = match &options.version {
        Some(version) => version.clone(),
        None => latest()?,
    };
    report(&current, &target, options.version.is_some());
    Ok(())
}

fn report(current: &Version, target: &Version, explicit: bool) {
    println!(
        "Installed: {current}\n{}: {target}",
        if explicit { "Requested" } else { "Latest" }
    );
    if should_update(current, target, explicit) {
        println!(
            "{} available{}.",
            if target < current {
                "Downgrade"
            } else {
                "Update"
            },
            if explicit { " (explicit target)" } else { "" }
        );
    } else if target.cmp_precedence(current).is_lt() {
        println!("Installed version is newer; no automatic downgrade.");
    } else {
        println!("Already up to date.");
    }
}

#[cfg(target_os = "linux")]
#[expect(
    clippy::disallowed_methods,
    reason = "the CLI is a console program: what it starts shares its console"
)]
mod linux {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fs::{self, File, OpenOptions};
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    const UNIT: &str = "hotline.service";
    /// The server's browser helper, installed beside the binary
    /// (`hotline_core::browser::helper`).
    const HELPER: &str = hotline_core::browser::helper::PROGRAM;

    fn io<T>(result: std::io::Result<T>) -> Result<T> {
        result.map_err(|error| error.to_string())
    }

    fn same_file(a: &Path, b: &Path) -> Result<bool> {
        let a = io(fs::metadata(a))?;
        let b = io(fs::metadata(b))?;
        Ok(a.dev() == b.dev() && a.ino() == b.ino())
    }

    fn validate_path(executable: &Path, target: &Path) -> Result<()> {
        if executable != target
            || io(fs::canonicalize(target))? != target
            || !io(fs::symlink_metadata(target))?.is_file()
        {
            return Err(GUIDANCE.into());
        }
        Ok(())
    }

    pub(super) fn validate_installation() -> Result<()> {
        let executable = io(std::env::current_exe())?;
        validate_path(&executable, Path::new(BINARY))?;
        let metadata = io(fs::metadata(BINARY))?;
        if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
            return Err(format!(
                "{BINARY} must be root-owned and not group/world-writable"
            ));
        }
        if std::env::var_os("APPIMAGE").is_some() || std::env::var_os("APPDIR").is_some() {
            return Err(GUIDANCE.into());
        }
        // A process waiting on another update must not replace the winner with its stale version.
        if !same_file(Path::new("/proc/self/exe"), Path::new(BINARY))? {
            return Err(
                "the installed executable changed; rerun /usr/local/bin/hotline update".into(),
            );
        }
        for (program, flag) in [("dpkg-query", "-S"), ("rpm", "-qf")] {
            match Command::new(program).args([flag, BINARY]).output() {
                Ok(result) if result.status.success() => {
                    return Err(format!(
                        "{BINARY} is owned by a package; use your package manager, not hotline update"
                    ));
                }
                // Both tools use 1 to report an unowned path. Other failures are not proof of safety.
                Ok(result) if result.status.code() == Some(1) => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Ok(result) => {
                    return Err(format!(
                        "cannot establish package ownership: {program} returned {}",
                        result.status
                    ));
                }
                Err(error) => {
                    return Err(format!(
                        "cannot establish package ownership: {program}: {error}"
                    ));
                }
            }
        }
        Ok(())
    }

    fn lock_parent(parent: &Path) -> Result<File> {
        let directory = io(File::open(parent))?;
        // Lock the directory inode, not a removable lockfile: concurrent updaters cannot split locks.
        // SAFETY: a live file descriptor and valid flock flags.
        if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(format!(
                "another update is running (cannot lock {}): {}",
                parent.display(),
                std::io::Error::last_os_error()
            ));
        }
        Ok(directory)
    }

    fn secure_parent(parent: &Path) -> Result<()> {
        // All ancestors must be root-owned and unwritable by other users.
        for path in parent.ancestors() {
            let metadata = io(fs::metadata(path))?;
            if metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
                return Err(format!(
                    "{} must be root-owned and not group/world-writable",
                    path.display()
                ));
            }
        }
        Ok(())
    }

    pub(super) fn update(options: &Options) -> Result<()> {
        let target_path = Path::new(BINARY);
        let parent = target_path
            .parent()
            .expect("BINARY is an absolute file path, so it has a directory");
        secure_parent(parent)?;
        let _lock = lock_parent(parent)?;
        validate_installation()?;
        let mut service = SystemService;
        let before = service.snapshot()?;
        let current = parse_version(env!("CARGO_PKG_VERSION"))?;
        if before.active {
            // Refuse an unhealthy or unsupported custom unit before writing anything.
            crate::door::runtime()
                .and_then(|runtime| service.probe(target_path, &current, &runtime))
                .map_err(|error| {
                    format!(
                        "the existing service is not ready for an update: {error}; nothing changed"
                    )
                })?;
        }
        let target = match &options.version {
            Some(version) => version.clone(),
            None => latest()?,
        };
        report(&current, &target, options.version.is_some());
        if !should_update(&current, &target, options.version.is_some()) {
            return Ok(());
        }
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x86_64",
            "aarch64" => "aarch64",
            other => return Err(format!("no server release for Linux {other}")),
        };
        let stem = format!("hotline-server_{target}_linux_{arch}");
        let asset = format!("{stem}.tar.gz");
        let work = io(tempfile::Builder::new()
            .prefix(".hotline-update-")
            .tempdir_in(parent))?;
        let archive = work.path().join(&asset);
        let base = format!("{RELEASES}/download/desktop-v{target}");
        let sums = output(&mut curl(&format!("{base}/checksums.txt")))?;
        output(
            curl(&format!("{base}/{asset}"))
                .arg("--output")
                .arg(&archive),
        )?;
        verify_checksum(&archive, &sums, &asset)?;
        let staged = work.path().join("hotline.new");
        extract_binary(&archive, &format!("{stem}/hotline"), &staged)?;
        // What the release can do is read from its binary, before anything
        // is replaced.
        unit_allows(
            &target,
            carries_mark(&staged)?,
            before.ambient.as_deref(),
            &before.exec,
        )?;
        // The browser helper beside the binary goes first, so the desk that
        // restarts finds a helper of its own version. A release from before
        // there was one has none, and an installed one stays, unused.
        let helper = format!("{stem}/{HELPER}");
        if archive_has(&archive, &helper)? {
            let staged_helper = work.path().join("hotline-browser.new");
            extract_binary(&archive, &helper, &staged_helper)?;
            prepare_binary(&staged_helper)?;
            io(fs::rename(&staged_helper, parent.join(HELPER)))?;
            sync_directory(parent)?;
        }
        replace(
            target_path,
            &staged,
            work,
            &mut service,
            &before,
            &target,
            &current,
        )?;
        println!(
            "Hotline {target} installed; {}. Room, pairings and unit unchanged.",
            if before.active {
                "service restarted and ready"
            } else {
                "service left stopped"
            }
        );
        Ok(())
    }

    fn verify_checksum(archive: &Path, sums: &[u8], asset: &str) -> Result<()> {
        let sums = std::str::from_utf8(sums).map_err(|_| "checksums.txt is not UTF-8")?;
        let mut matches = sums.lines().filter_map(|line| {
            let (hash, name) = line.split_once(char::is_whitespace)?;
            (name.trim_start().trim_start_matches('*') == asset).then_some(hash)
        });
        let expected = matches
            .next()
            .ok_or_else(|| format!("checksums.txt has no {asset}"))?;
        if matches.next().is_some()
            || expected.len() != 64
            || !expected.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(format!("invalid or duplicate checksum for {asset}"));
        }
        let mut file = io(File::open(archive))?;
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            let count = io(file.read(&mut buffer))?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        if !hex::encode(hash.finalize()).eq_ignore_ascii_case(expected) {
            return Err(format!(
                "SHA256 mismatch for {asset}; the installed binary was not changed"
            ));
        }
        Ok(())
    }

    /// Whether the archive holds `member`, by its exact path.
    fn archive_has(archive: &Path, member: &str) -> Result<bool> {
        let listed = io(Command::new("tar")
            .env_remove("TAR_OPTIONS")
            .arg("--list")
            .arg("--gzip")
            .arg("--file")
            .arg(archive)
            .stderr(Stdio::piped())
            .output())?;
        if !listed.status.success() {
            return Err(format!(
                "cannot list the archive: {}",
                String::from_utf8_lossy(&listed.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&listed.stdout)
            .lines()
            .any(|line| line == member))
    }

    fn extract_binary(archive: &Path, member: &str, staged: &Path) -> Result<()> {
        let file = io(OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(staged))?;
        // stdout extraction creates no archive paths, links, unit or room files. No wildcards.
        // Ignore TAR_OPTIONS, which could otherwise change selection or execute a checkpoint command.
        let result = io(Command::new("tar")
            .env_remove("TAR_OPTIONS")
            .arg("--extract")
            .arg("--gzip")
            .arg("--to-stdout")
            .arg("--no-recursion")
            .arg("--occurrence=1")
            .arg("--file")
            .arg(archive)
            .arg("--")
            .arg(member)
            .stdout(Stdio::from(file))
            .stderr(Stdio::piped())
            .output())?;
        if !result.status.success() {
            return Err(format!(
                "cannot extract {member}: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        let mut file = io(File::open(staged))?;
        let mut magic = [0; 4];
        io(file.read_exact(&mut magic))
            .map_err(|_| "archive member is not a server executable".to_string())?;
        if &magic != b"\x7fELF" {
            return Err("archive member is not a Linux ELF executable".into());
        }
        Ok(())
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Snapshot {
        active: bool,
        pid: u32,
        exec: String,
        /// The unit's AmbientCapabilities, as systemctl names them; none when
        /// systemctl did not give the property at all.
        ambient: Option<String>,
    }

    trait Service {
        fn snapshot(&mut self) -> Result<Snapshot>;
        fn restart_ready(&mut self, binary: &Path, version: &Version) -> Result<()>;
    }

    struct SystemService;

    fn systemctl(args: &[&str]) -> Result<String> {
        let bytes = output(
            Command::new("systemctl")
                .env("LC_ALL", "C")
                .arg("--no-pager")
                .args(args)
                .arg(UNIT),
        )?;
        String::from_utf8(bytes).map_err(|_| "systemctl returned invalid UTF-8".into())
    }

    fn parse_snapshot(text: &str) -> Result<Snapshot> {
        let properties: std::collections::HashMap<_, _> = text
            .lines()
            .filter_map(|line| line.split_once('='))
            .collect();
        let get = |key| properties.get(key).copied().unwrap_or("");
        if get("LoadState") != "loaded"
            || get("FragmentPath") != "/etc/systemd/system/hotline.service"
            || get("NeedDaemonReload") != "no"
        {
            return Err("hotline.service must be the loaded script-installed unit, with no pending daemon-reload; use systemctl status hotline.service to inspect it".into());
        }
        let exec = get("ExecStart");
        if exec.matches("{ path=").count() != 1
            || !exec.starts_with(&format!("{{ path={BINARY} ; argv[]={BINARY} serve "))
        {
            return Err(format!(
                "hotline.service ExecStart must directly run {BINARY} serve; {GUIDANCE}"
            ));
        }
        let pid: u32 = get("MainPID")
            .parse()
            .map_err(|_| "invalid hotline.service MainPID")?;
        let active = match (get("ActiveState"), get("SubState"), pid) {
            ("active", "running", 1..) => true,
            ("inactive", "dead", 0) => false,
            _ => {
                return Err(format!(
                    "hotline.service is in ambiguous state {}/{} (PID {pid}); wait for a stable running or stopped service before updating",
                    get("ActiveState"),
                    get("SubState")
                ));
            }
        };
        // systemctl includes volatile timing/status fields after argv[]. They must not influence identity.
        let exec = exec
            .split(" ; ignore_errors=")
            .next()
            .unwrap_or(exec)
            .to_owned();
        let ambient = properties
            .get("AmbientCapabilities")
            .map(|value| (*value).to_owned());
        Ok(Snapshot {
            active,
            pid,
            exec,
            ambient,
        })
    }

    impl Service for SystemService {
        fn snapshot(&mut self) -> Result<Snapshot> {
            parse_snapshot(&systemctl(&[
                "show",
                "--property=LoadState,FragmentPath,NeedDaemonReload,ExecStart,ActiveState,SubState,MainPID,AmbientCapabilities",
            ])?)
        }

        fn restart_ready(&mut self, binary: &Path, version: &Version) -> Result<()> {
            systemctl(&["restart"])?;
            let deadline = Instant::now() + Duration::from_secs(30);
            let runtime = crate::door::runtime()?;
            let mut stable_pid = 0;
            let mut successes = 0;
            let mut last_error = "service has not become ready".to_owned();
            while Instant::now() < deadline {
                let probe = self.probe(binary, version, &runtime);
                match probe {
                    Ok(pid) => {
                        successes = if stable_pid == pid { successes + 1 } else { 1 };
                        stable_pid = pid;
                        // Type=exec being active alone isn't ready. Require three successful Door probes.
                        if successes >= 3 {
                            return Ok(());
                        }
                    }
                    Err(error) => {
                        last_error = error;
                        successes = 0;
                        stable_pid = 0;
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(format!(
                "service did not become ready within 30 seconds: {last_error}"
            ))
        }
    }

    impl SystemService {
        fn probe(
            &mut self,
            binary: &Path,
            version: &Version,
            runtime: &tokio::runtime::Runtime,
        ) -> Result<u32> {
            let state = self.snapshot()?;
            if !state.active {
                return Err("service is stopped".into());
            }
            verify_process(state.pid, binary)?;
            let data = process_data(state.pid)?;
            let door = crate::door::running(&crate::room::Room::exact(data))?;
            if door.pid != state.pid || door.version != version.to_string() {
                return Err("Door does not belong to the expected service process/version".into());
            }
            runtime.block_on(async {
                tokio::time::timeout(
                    Duration::from_secs(2),
                    crate::door::ask(&door, "welcome", serde_json::json!({})),
                )
                .await
                .map_err(|_| "service Door readiness timed out".to_string())?
            })?;
            if self.snapshot()? != state {
                return Err("service changed during readiness probe".into());
            }
            Ok(state.pid)
        }
    }

    fn verify_process(pid: u32, binary: &Path) -> Result<()> {
        if !same_file(&PathBuf::from(format!("/proc/{pid}/exe")), binary)? {
            return Err("hotline.service MainPID is not running the installed executable".into());
        }
        Ok(())
    }

    fn data_from_process(args: &[u8], environment: &[u8]) -> Result<PathBuf> {
        let args = std::str::from_utf8(args).map_err(|_| "service command line is not UTF-8")?;
        let environment =
            std::str::from_utf8(environment).map_err(|_| "service environment is not UTF-8")?;
        let mut args = args.split_terminator('\0');
        let mut data = None;
        while let Some(arg) = args.next() {
            let value = if arg == "--data" {
                Some(args.next().ok_or("service --data has no value")?)
            } else {
                arg.strip_prefix("--data=")
            };
            if let Some(value) = value
                && data.replace(value).is_some()
            {
                return Err("service has duplicate --data flags".into());
            }
        }
        let data = data.or_else(|| environment.split('\0').find_map(|entry| entry.strip_prefix("HOTLINE_DATA_DIR=")))
            .filter(|path| !path.is_empty()).ok_or("cannot safely discover the service room; its unit must set HOTLINE_DATA_DIR or --data (the script-installed unit does)")?;
        Ok(PathBuf::from(data))
    }

    fn process_data(pid: u32) -> Result<PathBuf> {
        let proc = PathBuf::from(format!("/proc/{pid}"));
        let data = data_from_process(
            &io(fs::read(proc.join("cmdline")))?,
            &io(fs::read(proc.join("environ")))?,
        )?;
        if data.is_absolute() {
            Ok(data)
        } else {
            Ok(io(fs::read_link(proc.join("cwd")))?.join(data))
        }
    }

    fn sync_directory(path: &Path) -> Result<()> {
        io(File::open(path))?
            .sync_all()
            .map_err(|error| error.to_string())
    }

    fn prepare_binary(path: &Path) -> Result<()> {
        io(fs::set_permissions(path, fs::Permissions::from_mode(0o755)))?;
        io(File::open(path))?
            .sync_all()
            .map_err(|error| error.to_string())
    }

    fn restore(target: &Path, work: &Path) -> Result<()> {
        // Never consume the backup: even a failed directory fsync or recovery restart leaves it available.
        let rollback = work.join("hotline.rollback");
        // This name is reserved before replacement, so recovery allocates no
        // executable contents even when the filesystem has filled up.
        io(fs::rename(&rollback, target))?;
        sync_directory(
            target
                .parent()
                .expect("the installed binary's path is absolute, so it has a directory"),
        )?;
        sync_directory(work)
    }

    fn replace(
        target: &Path,
        staged: &Path,
        work: tempfile::TempDir,
        service: &mut impl Service,
        before: &Snapshot,
        version: &Version,
        previous: &Version,
    ) -> Result<()> {
        let directory = target
            .parent()
            .expect("the installed binary's path is absolute, so it has a directory");
        prepare_binary(staged)?;
        if service.snapshot()? != *before {
            return Err(
                "hotline.service changed while downloading; nothing replaced, retry when stable"
                    .into(),
            );
        }
        let backup = work.path().join("hotline.previous");
        if fs::hard_link(target, &backup).is_err() {
            io(fs::copy(target, &backup))?;
        }
        io(File::open(&backup))?
            .sync_all()
            .map_err(|error| error.to_string())?;
        // Reserve a second name now, not during an out-of-space recovery. On
        // filesystems without hard links, reserve the copy before risking the
        // installed executable; failure here leaves the installation untouched.
        let rollback = work.path().join("hotline.rollback");
        if fs::hard_link(&backup, &rollback).is_err() {
            io(fs::copy(&backup, &rollback))?;
        }
        io(File::open(&rollback))?
            .sync_all()
            .map_err(|error| error.to_string())?;
        sync_directory(work.path())?;
        sync_directory(directory)?;
        // From this point onward, failed recovery must not allow TempDir's destructor to erase the backup.
        let work = work.keep();
        if let Err(error) = fs::rename(staged, target) {
            let _ = fs::remove_dir_all(&work);
            return Err(format!(
                "cannot replace {}: {error}; original binary unchanged",
                target.display()
            ));
        }
        let mut restart_attempted = false;
        let activation: Result<()> = (|| {
            sync_directory(directory)?;
            sync_directory(&work)?;
            // Do not turn an externally stopped/stopping service back on. The lock serializes
            // updaters, not an administrator's concurrent systemctl commands.
            if service.snapshot()? != *before {
                return Err("service changed during replacement; refusing to restart it".into());
            }
            if before.active {
                restart_attempted = true;
                service.restart_ready(target, version)?;
            }
            Ok(())
        })();
        if let Err(error) = activation {
            let recovery = (|| {
                restore(target, &work)?;
                if restart_attempted {
                    service.restart_ready(target, previous)?;
                }
                Ok::<(), String>(())
            })();
            return match recovery {
                Ok(()) => {
                    let _ = fs::remove_dir_all(&work);
                    let _ = sync_directory(directory);
                    Err(format!(
                        "update failed: {error}; previous binary restored{}",
                        if restart_attempted {
                            " and service is ready again"
                        } else {
                            " (service was not restarted)"
                        }
                    ))
                }
                Err(recovery) => Err(format!(
                    "update failed: {error}; RECOVERY FAILED: {recovery}. Backup preserved at {}. Inspect systemctl status hotline.service and recover manually; room and unit were not changed",
                    backup.display()
                )),
            };
        }
        io(fs::remove_dir_all(&work))?;
        sync_directory(directory)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::collections::VecDeque;

        struct FakeService {
            state: Snapshot,
            restarts: Vec<String>,
            results: VecDeque<Result<()>>,
        }
        impl Service for FakeService {
            fn snapshot(&mut self) -> Result<Snapshot> {
                Ok(self.state.clone())
            }
            fn restart_ready(&mut self, _: &Path, version: &Version) -> Result<()> {
                self.restarts.push(version.to_string());
                self.results.pop_front().unwrap_or(Ok(()))
            }
        }
        fn fixture(
            active: bool,
        ) -> (
            tempfile::TempDir,
            PathBuf,
            tempfile::TempDir,
            PathBuf,
            FakeService,
        ) {
            let parent = tempfile::tempdir().unwrap();
            let target = parent.path().join("hotline");
            fs::write(&target, b"old binary").unwrap();
            let work = tempfile::tempdir_in(parent.path()).unwrap();
            let staged = work.path().join("new");
            fs::write(&staged, b"new binary").unwrap();
            let service = FakeService {
                state: Snapshot {
                    active,
                    pid: if active { 123 } else { 0 },
                    exec: BINARY.into(),
                    ambient: Some(String::new()),
                },
                restarts: vec![],
                results: VecDeque::new(),
            };
            (parent, target, work, staged, service)
        }
        fn apply(
            target: &Path,
            staged: &Path,
            work: tempfile::TempDir,
            service: &mut FakeService,
        ) -> Result<()> {
            let before = service.state.clone();
            replace(
                target,
                staged,
                work,
                service,
                &before,
                &Version::new(2, 0, 0),
                &Version::new(1, 0, 0),
            )
        }
        #[test]
        #[expect(
            clippy::verbose_file_reads,
            reason = "the handle opened before the swap must still read the old file"
        )]
        fn stopped_service_stays_stopped_and_replacement_is_atomic() {
            let (_parent, target, work, staged, mut service) = fixture(false);
            let mut old = File::open(&target).unwrap();
            apply(&target, &staged, work, &mut service).unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"new binary");
            assert_eq!(fs::metadata(&target).unwrap().mode() & 0o777, 0o755);
            let mut bytes = Vec::new();
            old.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, b"old binary");
            assert_eq!(service.restarts, [] as [String; 0]);
        }
        #[test]
        fn active_service_restarts_into_the_requested_version() {
            let (_parent, target, work, staged, mut service) = fixture(true);
            apply(&target, &staged, work, &mut service).unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"new binary");
            assert_eq!(service.restarts, ["2.0.0"]);
        }
        #[test]
        fn service_change_during_download_prevents_replacement() {
            let (_parent, target, work, staged, mut service) = fixture(true);
            let before = service.state.clone();
            service.state.active = false;
            service.state.pid = 0;
            assert!(
                replace(
                    &target,
                    &staged,
                    work,
                    &mut service,
                    &before,
                    &Version::new(2, 0, 0),
                    &Version::new(1, 0, 0)
                )
                .is_err()
            );
            assert_eq!(fs::read(&target).unwrap(), b"old binary");
            assert_eq!(service.restarts, [] as [String; 0]);
        }
        #[test]
        fn failed_atomic_restore_does_not_consume_backup() {
            let dir = tempfile::tempdir().unwrap();
            let backup = dir.path().join("previous");
            fs::write(&backup, b"old binary").unwrap();
            let invalid_target = dir.path().join("directory-not-a-binary");
            fs::create_dir(&invalid_target).unwrap();
            fs::hard_link(&backup, dir.path().join("hotline.rollback")).unwrap();
            assert!(restore(&invalid_target, dir.path()).is_err());
            assert_eq!(fs::read(&backup).unwrap(), b"old binary");
        }
        #[test]
        fn active_service_restarts_and_failed_readiness_rolls_back() {
            let (_parent, target, work, staged, mut service) = fixture(true);
            service.results.push_back(Err("not ready".into()));
            let original_inode = fs::metadata(&target).unwrap().ino();
            let error = apply(&target, &staged, work, &mut service).unwrap_err();
            assert!(error.contains("previous binary restored"));
            assert_eq!(fs::read(&target).unwrap(), b"old binary");
            // Recovery reuses the reserved inode rather than allocating another
            // executable's worth of space after activation has failed.
            assert_eq!(fs::metadata(&target).unwrap().ino(), original_inode);
            assert_eq!(service.restarts, ["2.0.0", "1.0.0"]);
        }
        #[test]
        fn failed_recovery_preserves_backup() {
            let (_parent, target, work, staged, mut service) = fixture(true);
            let backup = work.path().join("hotline.previous");
            service
                .results
                .extend([Err("new failed".into()), Err("old failed".into())]);
            let error = apply(&target, &staged, work, &mut service).unwrap_err();
            assert!(error.contains("RECOVERY FAILED"));
            assert_eq!(fs::read(backup).unwrap(), b"old binary");
        }
        #[test]
        fn checksum_must_match_one_exact_asset() {
            let dir = tempfile::tempdir().unwrap();
            let archive = dir.path().join("asset");
            fs::write(&archive, b"abc").unwrap();
            let sum = hex::encode(Sha256::digest(b"abc"));
            let line = format!("{sum}  archive.tar.gz\n");
            assert!(verify_checksum(&archive, line.as_bytes(), "archive.tar.gz").is_ok());
            for sums in [
                format!("{sum}  other\n"),
                line.repeat(2),
                format!("{}  archive.tar.gz", "0".repeat(64)),
                "bad  archive.tar.gz".into(),
            ] {
                assert!(verify_checksum(&archive, sums.as_bytes(), "archive.tar.gz").is_err());
            }
        }
        #[test]
        fn validates_self_path_and_rejects_symlinks() {
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("hotline");
            fs::write(&target, b"binary").unwrap();
            assert!(validate_path(&target, &target).is_ok());
            assert!(validate_path(Path::new("/usr/bin/hotline-app"), &target).is_err());
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(validate_path(&link, &link).is_err());
        }
        #[test]
        fn directory_lock_blocks_a_second_updater() {
            let dir = tempfile::tempdir().unwrap();
            let first = lock_parent(dir.path()).unwrap();
            assert!(lock_parent(dir.path()).is_err());
            drop(first);
            assert!(lock_parent(dir.path()).is_ok());
        }
        fn properties(active: &str, sub: &str, pid: u32) -> String {
            format!(
                "LoadState=loaded\nFragmentPath=/etc/systemd/system/hotline.service\nNeedDaemonReload=no\nExecStart={{ path={BINARY} ; argv[]={BINARY} serve --store file ; ignore_errors=no ; }}\nActiveState={active}\nSubState={sub}\nMainPID={pid}\n"
            )
        }
        #[test]
        fn service_must_be_unambiguous_and_use_our_binary() {
            assert!(
                parse_snapshot(&properties("active", "running", 123))
                    .unwrap()
                    .active
            );
            assert!(
                !parse_snapshot(&properties("inactive", "dead", 0))
                    .unwrap()
                    .active
            );
            for (active, sub, pid) in [
                ("activating", "start", 123),
                ("deactivating", "stop", 123),
                ("failed", "failed", 0),
                ("active", "exited", 0),
                ("inactive", "dead", 123),
            ] {
                assert!(parse_snapshot(&properties(active, sub, pid)).is_err());
            }
            assert!(
                parse_snapshot(
                    &properties("active", "running", 123).replace(BINARY, "/usr/bin/hotline-app")
                )
                .is_err()
            );
            assert!(
                parse_snapshot(
                    &properties("active", "running", 123)
                        .replace("NeedDaemonReload=no", "NeedDaemonReload=yes")
                )
                .is_err()
            );
            // An ambient set systemd did not give is unknown, not empty.
            let running = properties("active", "running", 123);
            assert_eq!(parse_snapshot(&running).unwrap().ambient, None);
            let said = |set: &str| {
                parse_snapshot(&format!("{running}AmbientCapabilities={set}\n"))
                    .unwrap()
                    .ambient
            };
            assert_eq!(said(""), Some(String::new()));
            assert_eq!(
                said("cap_net_bind_service"),
                Some("cap_net_bind_service".into())
            );
        }
        #[test]
        fn room_discovery_respects_data_override() {
            let env = b"HOME=/var/lib/hotline\0HOTLINE_DATA_DIR=/var/lib/hotline/room\0";
            assert_eq!(
                data_from_process(b"hotline\0serve\0", env).unwrap(),
                Path::new("/var/lib/hotline/room")
            );
            for args in [
                b"hotline\0serve\0--data\0/custom\0".as_slice(),
                b"hotline\0serve\0--data=/custom\0",
            ] {
                assert_eq!(data_from_process(args, env).unwrap(), Path::new("/custom"));
            }
            assert!(data_from_process(b"hotline\0serve\0", b"HOME=/home/hotline\0").is_err());
        }
        #[test]
        fn only_exact_archive_binary_is_extracted() {
            let dir = tempfile::tempdir().unwrap();
            let stem = "hotline-server_2.0.0_linux_x86_64";
            let pack = dir.path().join(stem);
            fs::create_dir(&pack).unwrap();
            fs::write(pack.join("hotline"), b"\x7fELFtest").unwrap();
            fs::write(pack.join("hotline.service"), b"do not install").unwrap();
            let archive = dir.path().join("archive.tar.gz");
            assert!(
                Command::new("tar")
                    .env_remove("TAR_OPTIONS")
                    .arg("-czf")
                    .arg(&archive)
                    .arg("-C")
                    .arg(dir.path())
                    .arg(stem)
                    .status()
                    .unwrap()
                    .success()
            );
            let staged = dir.path().join("staged");
            extract_binary(&archive, &format!("{stem}/hotline"), &staged).unwrap();
            assert_eq!(fs::read(staged).unwrap(), b"\x7fELFtest");
            assert!(!dir.path().join("hotline.service").exists());
            assert!(
                extract_binary(&archive, "other/hotline", &dir.path().join("missing")).is_err()
            );
            assert!(archive_has(&archive, &format!("{stem}/hotline")).unwrap());
            assert!(!archive_has(&archive, &format!("{stem}/{HELPER}")).unwrap());
            assert!(!archive_has(&archive, "hotline").unwrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options(args: &[&str]) -> Result<Options> {
        Options::parse(&args.iter().map(ToString::to_string).collect::<Vec<_>>())
    }
    #[test]
    fn strict_update_options() {
        assert_eq!(
            options(&[]).unwrap(),
            Options {
                check: false,
                version: None
            }
        );
        assert!(options(&["--check", "--version=1.2.3"]).unwrap().check);
        assert_eq!(
            options(&["--version", "1.2.3"]).unwrap().sudo_command(),
            "sudo /usr/local/bin/hotline update --version 1.2.3"
        );
        for args in [
            vec!["--version"],
            vec!["--version", "v1.2.3"],
            vec!["--version", "1.2"],
            vec!["--version", "1.2.3-beta"],
            vec!["--version", "../foo"],
            vec!["--version", "1.2.3", "--version", "2.0.0"],
            vec!["--check", "--check"],
            vec!["--data", "/room"],
            vec!["--help"],
        ] {
            assert!(options(&args).is_err(), "{args:?}");
        }
    }
    #[test]
    fn an_older_release_is_never_put_under_a_unit_it_cannot_run_safely() {
        let low_port = Some("cap_net_bind_service");
        let none = Some("");
        let argv = |flags: &str| {
            format!(
                "{{ path=/usr/local/bin/hotline ; argv[]=/usr/local/bin/hotline serve --store file {flags} ; ignore_errors=no"
            )
        };
        let own = argv("--listen 10.0.0.5:443 --public-url https://203.0.113.5 --tls letsencrypt");
        let own_high =
            argv("--listen 10.0.0.5:9443 --tls=letsencrypt --public-url https://203.0.113.5");
        let plain = argv("--listen 10.0.0.5:9443 --public-url https://203.0.113.5:9443");
        let old = Version::new(0, 52, 1);
        let refused = unit_allows(&old, false, low_port, &plain).unwrap_err();
        assert!(refused.contains("every program teammates run"), "{refused}");
        assert!(refused.contains("Nothing changed"), "{refused}");
        // Any ambient grant, however the unit or a drop-in wrote it: systemd's
        // loaded set is what a release would run with.
        for granted in [
            "CAP_NET_BIND_SERVICE",
            "cap_net_raw cap_net_bind_service",
            "cap_chown",
        ] {
            assert!(
                unit_allows(&old, false, Some(granted), &plain).is_err(),
                "{granted}"
            );
        }
        // systemd not saying is not systemd saying there is none.
        let refused = unit_allows(&old, false, None, &plain).unwrap_err();
        assert!(refused.contains("did not say"), "{refused}");
        for exec in [&own, &own_high] {
            let refused = unit_allows(&old, false, none, exec).unwrap_err();
            assert!(refused.contains("--tls letsencrypt"), "{refused}");
        }
        // A port below 1024 with no grant (in either form), or none to read.
        for flags in [
            "--listen 10.0.0.5:443",
            "--listen=[2001:db8::5]:80",
            "--public-url https://203.0.113.5",
        ] {
            assert!(
                unit_allows(&old, false, none, &argv(flags)).is_err(),
                "{flags}"
            );
        }
        // An older release under a unit that needs none of it is as before.
        assert_eq!(unit_allows(&old, false, none, &plain), Ok(()));
        assert_eq!(
            unit_allows(&old, false, none, &argv("--listen=[2001:db8::5]:9443")),
            Ok(())
        );
        // A release whose binary carries the mark may have all of it, whatever its number.
        for target in ["0.53.0-beta.8", "0.53.0", "0.54.1"] {
            assert_eq!(
                unit_allows(&parse_version(target).unwrap(), true, low_port, &own),
                Ok(()),
                "{target}"
            );
            assert_eq!(
                unit_allows(&parse_version(target).unwrap(), true, None, &own),
                Ok(()),
                "{target}"
            );
        }
    }

    #[test]
    fn a_release_is_judged_by_the_mark_in_its_own_binary() {
        let dir = tempfile::tempdir().unwrap();
        let mark = crate::ambient::MARK.as_bytes();
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        // Across the edge of a piece read, and at the very end.
        let mut across = vec![0x7f; (1 << 16) - 10];
        across.extend_from_slice(mark);
        across.extend(vec![0; 100_000]);
        assert!(carries_mark(&write("across", &across)).unwrap());
        let mut last = vec![1; 3 << 16];
        last.extend_from_slice(mark);
        assert!(carries_mark(&write("last", &last)).unwrap());
        // An older binary has none, nor one with only part of it.
        let mut part = vec![2; 200_000];
        part.extend_from_slice(&mark[..mark.len() - 1]);
        assert!(!carries_mark(&write("part", &part)).unwrap());
        assert!(!carries_mark(&write("empty", b"")).unwrap());
        // This file's MARK is the installer's, byte for byte.
        let installer = include_str!("../../../site/public/install");
        assert!(
            installer.contains(crate::ambient::MARK),
            "site/public/install looks for another mark"
        );
    }

    #[test]
    fn semantic_versions_never_accidentally_downgrade() {
        let current = Version::new(1, 9, 0);
        assert!(should_update(&current, &Version::new(1, 10, 0), false));
        assert!(!should_update(&current, &Version::new(1, 8, 0), false));
        assert!(should_update(&current, &Version::new(1, 8, 0), true));
        assert!(!should_update(&current, &current, true));
        assert!(!should_update(
            &parse_version("1.9.0+dev").unwrap(),
            &current,
            false
        ));
    }
}
