//! The DevTools protocol over a pipe, which is how the desk asks a throwaway
//! headless Chromium for its own cookies.
//!
//! The browser is launched with [`PIPE_ARG`]: it reads commands from its file
//! descriptor 3 and writes answers to its descriptor 4, each message one JSON
//! text ended by a NUL byte. Nothing listens on a port, so no other process on
//! the machine (another user, or a teammate's shell that can reach loopback)
//! can connect to the instance while it holds the person's decrypted cookies.
//!
//! The two pipes are close-on-exec from the call that makes them (see
//! [`private_pipe`]), so no other process the desk starts meanwhile, on any
//! thread, inherits an end. The ends the browser gets at 3 and 4 are meant to
//! survive its exec, and whatever the browser itself starts may inherit them
//! too; that is the browser's own process tree, running as the person.

use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::pipe;
use tokio::process::{Child, Command};

/// Chromium's switch for DevTools over descriptors 3 and 4 instead of a port.
pub(super) const PIPE_ARG: &str = "--remote-debugging-pipe";

/// The most one message from the browser may hold. A whole cookie jar is a
/// few megabytes; past this something is wrong and the read stops rather than
/// growing without end.
const MOST: usize = 64 * 1024 * 1024;

/// One message as the pipe carries it: the JSON text, then a NUL. JSON writes
/// a NUL inside a string as `\u0000`, so the text itself never holds one.
pub(super) fn encode(message: &Value) -> Vec<u8> {
    let mut bytes = message.to_string().into_bytes();
    bytes.push(0);
    bytes
}

/// Splits what the browser writes back into whole messages, however the
/// reads happen to cut it: a message may arrive across several reads, and
/// one read may end several.
#[derive(Default)]
pub(super) struct Frames {
    pending: Vec<u8>,
}

impl Frames {
    /// The messages `bytes` completes, without their NULs, in order. What is
    /// left of an unfinished one is kept for the next read.
    /// A message longer than [`MOST`], ended or not, is refused before it is
    /// kept.
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        let mut done = Vec::new();
        let mut rest = bytes;
        loop {
            let end = rest.iter().position(|byte| *byte == 0);
            let part = &rest[..end.unwrap_or(rest.len())];
            if self.pending.len() + part.len() > MOST {
                self.pending = Vec::new();
                return Err("The browser's answer was too large.".into());
            }
            self.pending.extend_from_slice(part);
            let Some(end) = end else {
                return Ok(done);
            };
            done.push(std::mem::take(&mut self.pending));
            rest = &rest[end + 1..];
        }
    }
}

/// The desk's ends of the browser's two pipes.
pub(super) struct Pipe {
    commands: pipe::Sender,
    answers: pipe::Receiver,
    frames: Frames,
    ready: VecDeque<Vec<u8>>,
    last_id: u64,
    /// The last bytes came from reading the descriptor directly, so the next
    /// read starts there too (see [`Pipe::next_read`]).
    direct: bool,
}

/// Spawns `command` with descriptor 3 reading what the desk writes and
/// descriptor 4 writing what the desk reads, and returns the desk's ends.
pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Pipe)> {
    // Every end is close-on-exec from the call that made it, so nothing else
    // the desk starts inherits one; only the copies made at 3 and 4 below
    // survive into the browser.
    let [(child_reads, commands), (answers, child_writes)] = private_pipes()?;
    // The browser reads and writes its ends the ordinary, blocking way.
    blocking(&child_reads)?;
    blocking(&child_writes)?;
    let (read, write) = (child_reads.as_raw_fd(), child_writes.as_raw_fd());
    // SAFETY: the closure runs in the forked child before exec. It calls only
    // `fcntl` and `dup2`, which are async-signal-safe, allocates nothing and
    // takes no lock. The two descriptors it names are open in the parent
    // until `spawn` returns, because `child_reads` and `child_writes` are
    // held until after it, so they are open in the child too.
    unsafe {
        command.pre_exec(move || onto_three_and_four(read, write));
    }
    // The desk's ends are made ready before the browser starts, so nothing
    // that can fail stands between the launch and the caller's cleanup guard.
    let pipe = Pipe {
        commands: pipe::Sender::from_owned_fd(commands)?,
        answers: pipe::Receiver::from_owned_fd(answers)?,
        frames: Frames::default(),
        ready: VecDeque::new(),
        last_id: 0,
        direct: false,
    };
    let child = command.spawn()?;
    // The browser holds its own ends now. Closing ours here means its exit
    // reads as the end of the answers rather than a wait for nothing.
    drop((child_reads, child_writes));
    Ok((child, pipe))
}

/// Two pipes, each as its read end then its write end, every end
/// close-on-exec from the call that opens it. Linux makes them with
/// `pipe2(O_CLOEXEC)`.
#[cfg(target_os = "linux")]
fn private_pipes() -> io::Result<[(OwnedFd, OwnedFd); 2]> {
    fn one() -> io::Result<(OwnedFd, OwnedFd)> {
        use std::os::fd::FromRawFd;
        let mut fds: [libc::c_int; 2] = [-1; 2];
        // SAFETY: `pipe2` writes two descriptors into the array it is given,
        // which holds two.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both descriptors were just opened by `pipe2` and nothing
        // else owns them.
        Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
    }
    Ok([one()?, one()?])
}

/// Two pipes, each as its read end then its write end, every end
/// close-on-exec from the call that opens it. macOS has no `pipe2`, and
/// `pipe` then `fcntl` leaves a moment in which a process another thread
/// starts would inherit the ends. So each pipe is a FIFO made in a fresh
/// directory only the person's user can open (which a confined teammate's
/// shell cannot reach either), opened from both sides with `open`, which sets
/// close-on-exec in the same call (std opens every file `O_CLOEXEC`), and
/// unlinked at once.
#[cfg(not(target_os = "linux"))]
fn private_pipes() -> io::Result<[(OwnedFd, OwnedFd); 2]> {
    let place = tempfile::Builder::new()
        .prefix("hotline-devtools-")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir()?;
    Ok([
        fifo(place.path(), "commands")?,
        fifo(place.path(), "answers")?,
    ])
}

#[cfg(not(target_os = "linux"))]
fn fifo(place: &std::path::Path, name: &str) -> io::Result<(OwnedFd, OwnedFd)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    let path = place.join(name);
    let named = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: `named` is a NUL-ended path that outlives the call.
    if unsafe { libc::mkfifo(named.as_ptr(), 0o600) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // The read side first: opening a FIFO to write without blocking fails
    // until something has it open to read.
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .and_then(|read| {
            let write = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)?;
            Ok((OwnedFd::from(read), OwnedFd::from(write)))
        });
    let unlinked = std::fs::remove_file(&path);
    let ends = opened?;
    unlinked?;
    Ok(ends)
}

/// Clears `O_NONBLOCK` on one end. Each end is its own open file, so this
/// does not touch the desk's end of the same pipe.
fn blocking(end: &OwnedFd) -> io::Result<()> {
    let fd = end.as_raw_fd();
    // SAFETY: `fcntl` with F_GETFL and F_SETFL takes a descriptor we own and
    // plain flags, and touches no memory of ours.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// In the child: put `read` at descriptor 3 and `write` at 4. Each is first
/// copied to 5 or above, close-on-exec, so neither can be overwritten by the
/// other's move when one of them already sits at 3 or 4; `dup2` then clears
/// close-on-exec on the two the browser keeps.
fn onto_three_and_four(read: RawFd, write: RawFd) -> io::Result<()> {
    fn checked(result: libc::c_int) -> io::Result<libc::c_int> {
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(result)
        }
    }
    // SAFETY: `fcntl` with F_DUPFD_CLOEXEC and `dup2` take plain descriptor
    // numbers and touch no memory of ours; a bad descriptor is an error code.
    unsafe {
        let read = checked(libc::fcntl(read, libc::F_DUPFD_CLOEXEC, 5))?;
        let write = checked(libc::fcntl(write, libc::F_DUPFD_CLOEXEC, 5))?;
        checked(libc::dup2(read, 3))?;
        checked(libc::dup2(write, 4))?;
    }
    Ok(())
}

impl Pipe {
    /// Sends one command and waits for its answer: the `result`, or the
    /// browser's own `error` object as the inner `Err`. The outer `Err` is the
    /// pipe failing. Events and other answers in between are passed over.
    pub(super) async fn call(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Result<Value, Value>, String> {
        self.last_id += 1;
        let id = self.last_id;
        self.commands
            .write_all(&encode(
                &json!({"id": id, "method": method, "params": params}),
            ))
            .await
            .map_err(|error| format!("Could not ask the browser for its cookies: {error}"))?;
        let mut chunk = vec![0; 64 * 1024];
        loop {
            while let Some(frame) = self.ready.pop_front() {
                let Ok(reply) = serde_json::from_slice::<Value>(&frame) else {
                    continue;
                };
                if reply.get("id").and_then(Value::as_u64) != Some(id) {
                    continue;
                }
                if let Some(error) = reply.get("error") {
                    return Ok(Err(error.clone()));
                }
                return Ok(Ok(reply.get("result").cloned().unwrap_or(Value::Null)));
            }
            let read = self
                .next_read(&mut chunk)
                .await
                .map_err(|error| format!("The browser's debugging pipe failed: {error}"))?;
            if read == 0 {
                return Err("The browser closed its debugging pipe before answering.".into());
            }
            self.ready.extend(self.frames.push(&chunk[..read])?);
        }
    }

    /// The next bytes from the browser, 0 at its end. On macOS a FIFO is not
    /// always woken again while one large blocking write refills it (a
    /// browser writes a whole jar of a few hundred kilobytes in one call), so
    /// tokio's edge-triggered wait can sleep on bytes already there. If the
    /// wait goes quiet, the descriptor is read directly, which sees them,
    /// and is read directly again until it is empty, so the rest of a large
    /// answer does not wait out one quiet spell per refill.
    async fn next_read(&mut self, chunk: &mut [u8]) -> io::Result<usize> {
        /// How long a quiet wait lasts before the pipe is looked at directly.
        const NUDGE: std::time::Duration = std::time::Duration::from_millis(50);
        loop {
            if !std::mem::take(&mut self.direct) {
                // `read` is cancel-safe: a timed-out wait has taken nothing.
                if let Ok(read) = tokio::time::timeout(NUDGE, self.answers.read(chunk)).await {
                    return read;
                }
            }
            // A read straight from the descriptor never waits, so without
            // this a browser that keeps writing would keep the read from ever
            // handing the runtime back, and the deadline around it would not
            // be looked at until the pipe happened to be empty.
            tokio::task::yield_now().await;
            // SAFETY: `read` on the desk's own end of the answers pipe, into
            // a buffer of `chunk.len()` bytes this function holds mutably.
            // The end is non-blocking, so this never waits.
            let read = unsafe {
                libc::read(
                    self.answers.as_raw_fd(),
                    chunk.as_mut_ptr().cast(),
                    chunk.len(),
                )
            };
            if let Ok(read) = usize::try_from(read) {
                self.direct = read > 0;
                return Ok(read);
            }
            let error = io::Error::last_os_error();
            // Nothing there yet, or a signal came first: look again.
            if !matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) {
                return Err(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pipe_message_is_its_json_ended_by_one_nul_and_reads_back_however_it_is_cut() {
        let first = json!({"id": 1, "method": "Storage.getCookies", "params": {"note": "a\u{0}b"}});
        let second = json!({"id": 2, "result": {"cookies": []}});
        let mut wire = encode(&first);
        // A NUL inside a string is escaped, so the only NUL ends the message.
        assert_eq!(wire.iter().filter(|byte| **byte == 0).count(), 1);
        assert_eq!(wire.last(), Some(&0));
        wire.extend(encode(&second));

        // Every way of cutting the two messages into two reads gives both back
        // whole and in order, including a cut just before or after a NUL.
        for cut in 0..=wire.len() {
            let mut frames = Frames::default();
            let mut got = frames.push(&wire[..cut]).unwrap();
            got.extend(frames.push(&wire[cut..]).unwrap());
            let got: Vec<Value> = got
                .iter()
                .map(|frame| serde_json::from_slice(frame).unwrap())
                .collect();
            assert_eq!(got, [first.clone(), second.clone()], "cut at {cut}");
        }

        // One byte at a time, and an empty read in between, change nothing.
        let mut frames = Frames::default();
        let mut got = Vec::new();
        for byte in &wire {
            got.extend(frames.push(&[]).unwrap());
            got.extend(frames.push(std::slice::from_ref(byte)).unwrap());
        }
        assert_eq!(got.len(), 2);
        assert_eq!(serde_json::from_slice::<Value>(&got[1]).unwrap(), second);
    }

    #[test]
    fn every_pipe_end_is_close_on_exec_from_the_call_that_opens_it() {
        use std::io::{Read, Write};
        for (read, write) in private_pipes().unwrap() {
            for end in [&read, &write] {
                // SAFETY: F_GETFD on a descriptor this test owns.
                let flags = unsafe { libc::fcntl(end.as_raw_fd(), libc::F_GETFD) };
                assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0);
            }
            blocking(&read).unwrap();
            let mut write = std::fs::File::from(write);
            write.write_all(b"through\0").unwrap();
            drop(write);
            let mut got = Vec::new();
            std::fs::File::from(read).read_to_end(&mut got).unwrap();
            assert_eq!(got, b"through\0");
        }
    }

    /// Shield: the limit holds for an ended message as well as an unended
    /// one, with the NUL arriving in the same read as the last bytes.
    #[test]
    fn an_answer_of_exactly_the_limit_is_read_and_one_byte_more_is_refused() {
        let chunk = vec![b'x'; 1024 * 1024];
        let whole = MOST / chunk.len();
        for (extra, fits) in [(0, true), (1, false)] {
            let mut frames = Frames::default();
            for _ in 0..whole - 1 {
                assert_eq!(frames.push(&chunk).unwrap().len(), 0);
            }
            let mut last = chunk.clone();
            last.extend(std::iter::repeat_n(b'x', extra));
            last.push(0);
            let got = frames.push(&last);
            if fits {
                let got = got.unwrap();
                assert_eq!(got.len(), 1);
                assert_eq!(got[0].len(), MOST);
            } else {
                assert_eq!(
                    got.err().as_deref(),
                    Some("The browser's answer was too large.")
                );
            }
        }
    }

    #[test]
    fn an_unended_answer_past_the_limit_stops_the_read() {
        let mut frames = Frames::default();
        let chunk = vec![b'x'; 1024 * 1024];
        let mut refused = None;
        for _ in 0..=MOST / chunk.len() {
            if let Err(error) = frames.push(&chunk) {
                refused = Some(error);
                break;
            }
        }
        assert_eq!(
            refused.as_deref(),
            Some("The browser's answer was too large.")
        );
    }

    #[tokio::test]
    async fn the_browser_is_given_its_two_pipes_and_no_other_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        // SAFETY: a copy of a descriptor this test owns, not close-on-exec, at a
        // number no shell uses for itself.
        let held = unsafe { libc::fcntl(listener.as_raw_fd(), libc::F_DUPFD, 100) };
        assert!(held >= 100);
        let mut command = crate::process::command("/bin/sh");
        command
            .args([
                "-c",
                &format!(
                    "if test -e /dev/fd/{held}; then said=held; else said=none; fi; \
                     printf '{{\"id\":1,\"result\":{{\"said\":\"%s\"}}}}\\0' $said >&4; read command <&3"
                ),
            ])
            .kill_on_drop(true);
        let (_child, mut pipe) = spawn(&mut command).unwrap();
        let answer = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            pipe.call("Storage.getCookies", json!({})),
        )
        .await
        .expect("the answer arrived in time")
        .unwrap()
        .unwrap();
        assert_eq!(answer["said"], "none");
    }

    /// A real child answering far more than one pipe buffer holds in ONE
    /// blocking write, after a pause, as a browser answers with a signed-in
    /// jar (a few hundred kilobytes), is read whole and in time. On macOS the
    /// FIFO raised no new wake-up as that write refilled it, and the read
    /// slept until the deadline.
    #[tokio::test]
    async fn an_answer_larger_than_a_pipe_buffer_arrives_whole() {
        let mut command = crate::process::command("/bin/sh");
        command
            .arg("-c")
            .arg(
                "sleep 1; /usr/bin/perl -e 'open(my $w, \">&=\", 4) or die; \
                 my $m = q({\"id\":1,\"result\":{\"s\":\") . (q(x) x 1000000) . q(\"}}) . chr(0); \
                 my $n = syswrite($w, $m); die \"short\" unless $n == length $m'; exec sleep 30",
            )
            .kill_on_drop(true);
        let (_child, mut pipe) = spawn(&mut command).unwrap();
        let answer = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            pipe.call("Storage.getCookies", json!({})),
        )
        .await
        .expect("the answer arrived in time")
        .unwrap()
        .unwrap();
        assert_eq!(answer["s"].as_str().map(str::len), Some(1_000_000));
    }

    /// A browser that never stops writing (small frames, none the answer)
    /// still meets the read's deadline: reading straight from the pipe while
    /// bytes keep coming must hand the runtime back each time, or the
    /// deadline around the read is never looked at. The deadline is 2 s; it
    /// must fire within 6. The runtime looks at its timers between passes
    /// of the read, not on each one, and every pass parses a pipe's worth
    /// of frames, so how late the deadline fires grows with how busy the
    /// machine is: 3.1 s and 3.5 s on a loaded CI runner (2026-12-09),
    /// where a bound of 3 failed. What is held here is that the overrun is
    /// bounded; the fault this guards, a read that never hands the runtime
    /// back, has no bound and meets the 10 s watch below. The runtime is on
    /// a thread of its own, watched from this one, so a read that pins it
    /// fails the test rather than hanging it.
    #[test]
    fn a_browser_that_never_stops_writing_still_meets_the_deadline() {
        let (told, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let mut command = crate::process::command("/usr/bin/perl");
                command
                    .arg("-e")
                    .arg(
                        r#"open(my $w, ">&=", 4) or die; my $m = (qq({"method":"x"}\0) x 400000); while (1) { syswrite($w, $m) or exit }"#,
                    )
                    .kill_on_drop(true);
                let (_child, mut pipe) = spawn(&mut command).unwrap();
                let started = std::time::Instant::now();
                let read = tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    pipe.call("Storage.getCookies", json!({})),
                )
                .await;
                told.send((read.is_err(), started.elapsed())).ok();
            });
        });

        let (timed_out, after) = heard
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the read pinned the runtime past its deadline");

        assert!(timed_out, "the flood never answers, so the deadline fires");
        eprintln!("the 2 s deadline fired after {after:?}");
        assert!(
            after < std::time::Duration::from_secs(6),
            "the 2 s deadline fired after {after:?}"
        );
    }
}
