//! `HOTLINE_TRACE_SENDS`: where the time between a person's message and its
//! line on the tape goes, for a desk run from a terminal.
//!
//! With the variable set (to anything but `0`), every person's line said to
//! a teammate's main conversation writes one line to stderr once it is on
//! the tape, and so does every start of a main session that no message is
//! waiting inside:
//!
//! ```text
//! [trace sends] ada message 14:09:12.785 | gate 8123 (behind computer joining +4) | stop 8130 | workspace 8131 | computer 9001 | briefing 9010 | agent 9500 | marker 9502 | started 9503 | line 9505
//! [trace sends] ada start (rebuild) 14:09:12.789 | workspace 2 | computer 2110 | briefing 2114 | agent 8090 | started 8091
//! ```
//!
//! Each step is milliseconds since the message reached the room (or the
//! start began), stamped as it ended:
//!
//! - `gate`: the teammate's start gate is held, and who held it meanwhile
//!   (the starts, restarts and swaps that took it while this waited, and when
//!   after the message each took it).
//! - `reply`: the line answered was looked up (a reply only).
//! - `close`: a chapter that went quiet was closed first.
//! - `stop`: the session of a closed chapter was stopped for the swap.
//! - `workspace`, `computer`, `briefing`, `agent`, `agent again`: the
//!   fresh start's parts. The folders bound and skills written; the computer
//!   brought up (or found unwanted); the tape read for the wake block and the
//!   agent built; the harness spawned and its session made or loaded (and a
//!   second one, when the old session would not load).
//! - `marker`: the chapter's marker was written.
//! - `started`: the session joined the room.
//! - `line`: the person's line is on the tape.
//!
//! Off, it costs a read of one flag where each step would be stamped.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::future::Future;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

static ON: LazyLock<bool> = LazyLock::new(|| {
    std::env::var_os("HOTLINE_TRACE_SENDS").is_some_and(|value| !value.is_empty() && value != "0")
});

/// The switch, turned on by a test that reads the lines back.
#[cfg(test)]
pub(super) static FORCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The lines written while [`FORCED`].
#[cfg(test)]
pub(super) static WRITTEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Each trace begun while [`FORCED`], as `persona what`: the moment its
/// steps are counted from, which a test waits for.
#[cfg(test)]
pub(super) static BEGUN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Who took a teammate's start gate, and when: the last few, across the room.
static HOLDERS: Mutex<VecDeque<(String, &'static str, Instant)>> = Mutex::new(VecDeque::new());
const HOLDERS_KEPT: usize = 64;

struct Trace {
    persona: String,
    what: String,
    began: Instant,
    wall: chrono::DateTime<chrono::Local>,
    steps: Vec<(&'static str, u128, Option<String>)>,
}

tokio::task_local! {
    static TRACE: RefCell<Trace>;
}

pub(super) fn on() -> bool {
    #[cfg(test)]
    if FORCED.load(std::sync::atomic::Ordering::SeqCst) {
        return true;
    }
    *ON
}

/// Runs a person's line under a trace, and writes the trace once it is done.
pub(super) async fn message<F: Future>(persona_id: &str, run: F) -> F::Output {
    traced(persona_id, "message".to_string(), run).await
}

/// Runs a start under a trace of its own, unless a message is already
/// tracing it: a message's swap shows its start among the message's steps.
pub(super) async fn start<F: Future>(persona_id: &str, run: F) -> F::Output {
    if TRACE.try_with(|_| ()).is_ok() {
        return run.await;
    }
    let what = match holders(persona_id).last() {
        Some((why, _)) if *why != "start" => format!("start ({why})"),
        _ => "start".to_string(),
    };
    traced(persona_id, what, run).await
}

async fn traced<F: Future>(persona_id: &str, what: String, run: F) -> F::Output {
    if !on() {
        return run.await;
    }
    let trace = RefCell::new(Trace {
        persona: persona_id.to_string(),
        what,
        began: Instant::now(),
        wall: chrono::Local::now(),
        steps: Vec::new(),
    });
    #[cfg(test)]
    {
        let trace = trace.borrow();
        BEGUN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(format!("{} {}", trace.persona, trace.what));
    }
    TRACE
        .scope(trace, async {
            let out = run.await;
            let _ = TRACE.try_with(|trace| {
                let line = render(&trace.borrow());
                eprintln!("{line}");
                #[cfg(test)]
                WRITTEN
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(line);
            });
            out
        })
        .await
}

fn render(trace: &Trace) -> String {
    let mut line = format!(
        "[trace sends] {} {} {}",
        trace.persona,
        trace.what,
        trace.wall.format("%H:%M:%S%.3f")
    );
    for (step, ms, note) in &trace.steps {
        let _ = write!(line, " | {step} {ms}");
        if let Some(note) = note {
            let _ = write!(line, " ({note})");
        }
    }
    line
}

/// Stamps a step of the message or start this task is tracing.
pub(super) fn step(name: &'static str) {
    if !on() {
        return;
    }
    let _ = TRACE.try_with(|trace| {
        let mut trace = trace.borrow_mut();
        let ms = trace.began.elapsed().as_millis();
        trace.steps.push((name, ms, None));
    });
}

/// Stamps the gate as held, saying who held it while this waited.
pub(super) fn gate_held(persona_id: &str) {
    if !on() {
        return;
    }
    let _ = TRACE.try_with(|trace| {
        let mut trace = trace.borrow_mut();
        let began = trace.began;
        // The holder the message found, and every one that took the gate
        // before the message did.
        let all = holders(persona_id);
        let first = all.iter().rposition(|(_, at)| *at < began).unwrap_or(0);
        let behind: Vec<String> = all[first..]
            .iter()
            .map(|(label, at)| match at.checked_duration_since(began) {
                Some(after) => format!("{label} +{}", after.as_millis()),
                None => format!("{label} -{}", began.duration_since(*at).as_millis()),
            })
            .collect();
        let ms = began.elapsed().as_millis();
        let note = (!behind.is_empty()).then(|| format!("behind {}", behind.join(", ")));
        trace.steps.push(("gate", ms, note));
    });
    let traced = TRACE.try_with(|_| ()).is_ok();
    holding(
        persona_id,
        if traced {
            "message"
        } else {
            "a delivery or retry"
        },
    );
}

/// Records that `label` has just taken the teammate's start gate.
pub(super) fn holding(persona_id: &str, label: &'static str) {
    if !on() {
        return;
    }
    let mut held = HOLDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    held.push_back((persona_id.to_string(), label, Instant::now()));
    while held.len() > HOLDERS_KEPT {
        held.pop_front();
    }
}

fn holders(persona_id: &str) -> Vec<(&'static str, Instant)> {
    HOLDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|(persona, _, _)| persona == persona_id)
        .map(|(_, label, at)| (*label, *at))
        .collect()
}
