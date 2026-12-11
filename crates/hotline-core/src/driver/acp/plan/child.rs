//! A harness's CLI started for one question about its login and ended after
//! it: Claude Code in stream-JSON mode, `codex app-server`. Nothing a
//! teammate runs is touched; the child is the desk's own, in a scratch
//! folder, in a process group of its own, and is ended by the id it was
//! spawned with.
//!
//! It speaks one JSON value per line both ways. When the conversation is
//! over its stdin is closed, which is how both CLIs are told to exit; one
//! still running after a short grace is killed, its whole group with it.
//!
//! A CLI that answers one command and exits by itself (`muse usage --json`,
//! `agy usage --json`) is run with [`output`] or [`Run::run`] instead: no
//! stdin at all, its stdout read to the end, and it and its group killed
//! when its time is up.

#[cfg(unix)]
use super::super::{GROUPS, lock};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

/// How long a child has to exit by itself once its stdin is closed.
const GRACE: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(2)
};

/// A line longer than this is not an answer worth reading: a CLI that
/// writes one is not the one the desk thinks it is.
const LINE_LIMIT: usize = 4 * 1024 * 1024;

pub(super) struct Probe {
    child: Child,
    /// The id it was spawned with, which is also its group's.
    id: Option<u32>,
    stdin: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
    /// Whether it has been reaped, after which its id is nobody's to kill.
    reaped: bool,
}

impl Probe {
    /// Starts `binary` with `args` in `cwd`, with the desk's environment,
    /// then the teammate's launch environment, then `extra`, over it.
    pub(super) fn spawn(
        binary: &Path,
        args: &[&str],
        env: &[(String, String)],
        extra: &[(&str, &str)],
        cwd: &Path,
    ) -> std::io::Result<Self> {
        std::fs::create_dir_all(cwd)?;
        let mut command = crate::process::command(binary);
        command
            .args(args)
            .envs(env.iter().cloned())
            .envs(extra.iter().copied())
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        #[cfg(windows)]
        crate::process_windows::prepare(&mut command);
        let mut child = command.spawn()?;
        let id = child.id();
        #[cfg(unix)]
        if let Some(id) = id {
            lock(&GROUPS).push(id as libc::pid_t);
        }
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            kill_group(id);
            let _ = child.start_kill();
            return Err(std::io::Error::other("the CLI gave no pipes"));
        };
        Ok(Self {
            child,
            id,
            stdin: Some(stdin),
            lines: BufReader::new(stdout).lines(),
            reaped: false,
        })
    }

    /// Writes one value as one line.
    pub(super) async fn send(&mut self, message: &Value) -> std::io::Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| std::io::Error::other("stdin is closed"))?;
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        stdin.write_all(&line).await?;
        stdin.flush().await
    }

    /// Reads lines until one `pick` takes, and gives what it took. `None`
    /// when the child closes its stdout first.
    pub(super) async fn answer<T>(
        &mut self,
        mut pick: impl FnMut(&Value) -> Option<T>,
    ) -> Option<T> {
        while let Ok(Some(line)) = self.lines.next_line().await {
            if line.len() > LINE_LIMIT {
                return None;
            }
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Some(taken) = pick(&value) {
                return Some(taken);
            }
        }
        None
    }

    /// Closes stdin, gives the child a moment to exit by itself, then kills
    /// its group by the id it was spawned with, and reaps it.
    pub(super) async fn end(mut self) {
        drop(self.stdin.take());
        if tokio::time::timeout(GRACE, self.child.wait())
            .await
            .is_err()
        {
            kill_group(self.id);
            let _ = self.child.start_kill();
            let _ = self.child.wait().await;
        }
        self.reaped = true;
        forget(self.id);
    }
}

/// A probe dropped without [`Probe::end`], by a caller that gave up on it:
/// its group goes with it.
impl Drop for Probe {
    fn drop(&mut self) {
        if !self.reaped {
            kill_group(self.id);
        }
    }
}

/// What `binary` with `args` wrote to stdout before it exited, started in
/// `cwd` with the desk's environment, then `env`, then `extra` over it, and
/// each of `remove` taken out of it. Its stdin is nothing and its stderr is
/// dropped. `None` when it could not be started, wrote more than a line's
/// worth, or had not exited within `bound`, in which case it is killed with
/// its group. It is always reaped.
pub(super) async fn output(
    binary: &Path,
    args: &[&str],
    env: &[(String, String)],
    extra: &[(&str, &str)],
    remove: &[&str],
    cwd: &Path,
    bound: Duration,
) -> Option<Vec<u8>> {
    let run = Run {
        args,
        env,
        extra,
        remove,
        cwd,
        bound,
        most: LINE_LIMIT,
        keep_stderr: false,
    };
    run.run(binary).await.ok().map(|ran| ran.stdout)
}

/// How a CLI that answers one command and exits is run ([`Run::run`]).
pub(in crate::driver::acp) struct Run<'a> {
    pub args: &'a [&'a str],
    /// The teammate's launch environment, over the desk's.
    pub env: &'a [(String, String)],
    /// Over both.
    pub extra: &'a [(&'a str, &'a str)],
    /// Taken out of all three.
    pub remove: &'a [&'a str],
    pub cwd: &'a Path,
    /// How long it has to exit.
    pub bound: Duration,
    /// The most it may write to stdout; more is no answer.
    pub most: usize,
    /// Whether the start of its stderr is kept, for the desk's log.
    pub keep_stderr: bool,
}

/// What a CLI run with [`Run::run`] wrote, and how it exited.
pub(in crate::driver::acp) struct Ran {
    pub stdout: Vec<u8>,
    /// The first [`STDERR_KEPT`] bytes of it, when asked for.
    pub stderr: Vec<u8>,
    pub success: bool,
    pub code: Option<i32>,
}

/// Why a CLI run with [`Run::run`] gave no answer.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::driver::acp) enum Unrun {
    /// It could not be started.
    Unstarted,
    /// It wrote more than it may, or could not be read or reaped.
    Overlong,
    /// It had not exited when its time was up, and was killed.
    Late,
}

/// How much of a CLI's stderr is kept: enough for a line in the log.
pub(super) const STDERR_KEPT: usize = 16 * 1024;

impl Run<'_> {
    /// Runs `binary`: no stdin at all, stdout read to the end (at most
    /// `most`), and the start of stderr kept when asked. It and its group
    /// are killed when it has not exited within `bound` or says too much,
    /// and it is always reaped.
    pub(in crate::driver::acp) async fn run(&self, binary: &Path) -> Result<Ran, Unrun> {
        std::fs::create_dir_all(self.cwd).map_err(|_| Unrun::Unstarted)?;
        let mut command = crate::process::command(binary);
        command
            .args(self.args)
            .envs(self.env.iter().cloned())
            .envs(self.extra.iter().copied());
        for name in self.remove {
            command.env_remove(name);
        }
        let stderr = if self.keep_stderr {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        };
        command
            .current_dir(self.cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(stderr)
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        #[cfg(windows)]
        crate::process_windows::prepare(&mut command);
        let mut child = command.spawn().map_err(|_| Unrun::Unstarted)?;
        let mut group = Group(child.id());
        #[cfg(unix)]
        if let Some(id) = group.0 {
            lock(&GROUPS).push(id as libc::pid_t);
        }
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let most = self.most;
        let ran = tokio::time::timeout(self.bound, async {
            let read_out = async {
                let mut bytes = Vec::new();
                stdout?
                    .take(most as u64 + 1)
                    .read_to_end(&mut bytes)
                    .await
                    .ok()?;
                (bytes.len() <= most).then_some(bytes)
            };
            // Only its start is kept; the pipe is closed after it.
            let read_err = async {
                let mut bytes = Vec::new();
                if let Some(stderr) = stderr {
                    let _ = stderr
                        .take(STDERR_KEPT as u64)
                        .read_to_end(&mut bytes)
                        .await;
                }
                bytes
            };
            let (stdout, stderr) = tokio::join!(read_out, read_err);
            let Some(stdout) = stdout else {
                return Err(Unrun::Overlong);
            };
            let status = child.wait().await.map_err(|_| Unrun::Overlong)?;
            Ok(Ran {
                stdout,
                stderr,
                success: status.success(),
                code: status.code(),
            })
        })
        .await;
        match ran {
            Ok(Ok(ran)) => {
                forget(group.0.take());
                Ok(ran)
            }
            failed => {
                let why = match failed {
                    Ok(Err(why)) => why,
                    _ => Unrun::Late,
                };
                kill_group(group.0.take());
                let _ = child.start_kill();
                let _ = child.wait().await;
                Err(why)
            }
        }
    }
}

/// The group of a child [`output`] started, killed if the caller gives up on
/// it before it is reaped.
struct Group(Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        kill_group(self.0.take());
    }
}

/// Kills a child's whole group by the id it was spawned with, and stops
/// counting it among the live ones. Only for a child not yet reaped.
fn kill_group(id: Option<u32>) {
    #[cfg(unix)]
    if let Some(id) = id {
        forget(Some(id));
        // Safety: the group is the one this probe made for its child, which
        // has not been reaped, so the id is still its.
        unsafe { libc::killpg(id as libc::pid_t, libc::SIGKILL) };
    }
    #[cfg(windows)]
    let _ = id;
}

/// Stops counting a group among the live ones.
fn forget(id: Option<u32>) {
    #[cfg(unix)]
    if let Some(id) = id {
        lock(&GROUPS).retain(|live| *live != id as libc::pid_t);
    }
    #[cfg(windows)]
    let _ = id;
}
