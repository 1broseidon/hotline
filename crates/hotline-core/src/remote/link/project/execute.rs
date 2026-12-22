use super::*;
use crate::contract::{DeskMode, Reach};
use crate::hands::{Asked, Call};
use crate::tools::{CommandState, OutputTail, RunCommand, ToolError, Workspace};

pub(super) const PAUSE: Duration = Duration::from_secs(60);
/// How long a teammate's card to work on this desk waits for the person,
/// who is often on a phone or away from the desk.
pub(super) const WORK_PAUSE: Duration = Duration::from_secs(300);
const MAX_ACTIVE: usize = 8;
/// The most of a command's output that crosses the link: its end.
const OUTPUT_MAX: usize = 60 * 1024;
/// Where a long answer is left inside a walled teammate's folder.
const OVERFLOW: &str = ".hotline-tool-output";
const NO_FOLDER: &str = "That desk could not open your folder there.";

/// What an operation runs under: the binding with the asking desk, the
/// asking teammate's id for this desk, and what let it through: the
/// person's answer to its card, their time for this teammate, or the
/// setting.
struct Held {
    binding: Binding,
    id: String,
    permit: work::Permit,
}

struct Pending<'a> {
    remote: &'a Remote,
    id: String,
    stop: CancellationToken,
    lease: CapabilityLease,
    window: ConsentWindow,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let mut access = lock(&self.remote.access);
        if access.active.remove(&self.id).is_some() {
            access.publish();
        }
    }
}

impl ProjectChannel {
    fn current(&self, desk: &str, who: &str) -> Result<Binding, String> {
        if self.cancel.is_cancelled()
            || self.route.is_cancelled()
            || !crate::paths::valid_persona_id(who)
        {
            return Err(DENIED.into());
        }
        let links = self.remote.link_registry()?;
        if links.live_generation(desk) != Some(self.generation)
            || !links
                .roster(desk)
                .is_some_and(|rows| rows.iter().any(|row| row.persona_id == who))
        {
            return Err(DENIED.into());
        }
        self.remote
            .desk_binding(desk, &self.key, &self.root)
            .ok_or_else(|| DENIED.into())
    }

    /// Whether what the operation started under still stands: the same
    /// binding, and a setting that still lets it run. Never allow ends
    /// everything. Ask every time lets run only what the person allowed on
    /// a card, once or for a time, so work the setting let through while it said Always allow
    /// does not start once it says Ask.
    fn holds(&self, desk: &str, who: &str, held: &Held) -> Result<bool, String> {
        Ok(self.current(desk, who)? == held.binding
            && match self.work_mode(desk) {
                DeskMode::Always => true,
                DeskMode::Ask => held.permit != work::Permit::Setting,
                DeskMode::Never => false,
            })
    }

    /// Lists the operation as running here.
    fn start(
        &self,
        held: &Held,
        desk: &str,
        who: &str,
        id: &str,
        call: &Call,
    ) -> Result<Pending<'_>, String> {
        let mut access = lock(&self.remote.access);
        if access.active.len() >= MAX_ACTIVE || access.active.contains_key(id) {
            return Err(BUSY.into());
        }
        let (name, desk_name) = work::names(&self.remote.agents()?.log, desk, who);
        let view = DeskOperation {
            id: id.into(),
            action: call.tool.into(),
            path: call.path().into(),
            name,
            desk_name,
            detail: if call.tool == "shell" {
                call.shown(None).text
            } else {
                call.shown(None).pattern.unwrap_or_default()
            },
        };
        let window = ConsentWindow::new(PAUSE);
        let lease = CapabilityEpoch::default().lease();
        let stop = self.cancel.child_token();
        access.active.insert(
            id.into(),
            Running {
                teammate: who.to_owned(),
                view,
                window,
                stop: stop.clone(),
                lease: lease.clone(),
                work: held.id.clone(),
            },
        );
        access.publish();
        Ok(Pending {
            remote: &self.remote,
            id: id.into(),
            stop,
            lease,
            window,
        })
    }

    pub(crate) async fn mcp(
        self,
        desk: &str,
        who: &str,
        target: &str,
        turn: &str,
        request: Value,
    ) -> Result<Value, String> {
        if target != self.remote.status_desktop_id() || !hands::uuid(turn) {
            return Err(DENIED.into());
        }
        if request["method"] == "hotline/home" {
            return self.home_request(desk, who, turn, request).await;
        }
        // Hold the same activity gate through a remote task as through a
        // local turn. Movement itself takes the exclusive side of the gate.
        let room = self.remote.move_activity_room()?;
        let _activity = room.working()?;
        if request["method"] == "hotline/tools" {
            return self.space_tools(desk, who, request).await;
        }
        if home_pending(&self.remote.root) {
            return Err("Teammates are moving.".into());
        }
        if request["method"] == "hotline/computer" {
            return self.space_computer(desk, who, turn, request).await;
        }
        let request: hands::Message = serde_json::from_value(request).map_err(|_| INVALID)?;
        // The teammate's reach as its desk said it, or its workspace when
        // it said none: this desk applies it, whatever the other desk does.
        let (asked, reach) = request.read()?;
        let id = &request.id;
        let binding = self.current(desk, who)?;
        let work = work::id(&binding, who);
        let mode = self.work_mode(desk);
        let call = match asked {
            Asked::List => {
                // Who could answer a card is said only while one would be
                // raised, and only to a desk that reads it.
                let ask = (mode == DeskMode::Ask && self.takes(desk, linked::DESK_HOST))
                    .then(|| self.remote.who_answers());
                return Ok(listing(
                    id,
                    mode != DeskMode::Never && self.takes_work(desk),
                    shell_offered(reach),
                    ask,
                ));
            }
            Asked::Call(call) => call,
        };
        if !self.takes_work(desk) {
            return Err(DENIED.into());
        }
        // The setting, then the person's answer while it says Ask every
        // time, decide below.
        if mode == DeskMode::Never {
            return Err(hands::WORK_OFF.into());
        }
        // Where the call starts: the home folder anywhere on this desk, or
        // the teammate's own folder, made when it first runs.
        let home = self.remote.work_home()?;
        let place = match reach {
            Reach::Machine => home.clone(),
            Reach::Workspace => self.remote.work_folder(desk, who),
        };
        if call.tool == "shell" && !shell_offered(reach) {
            return Err(hands::WORK_NO_SHELL.into());
        }
        // The setting is a file here: no file tool from another desk
        // reads or changes it, or anything else of Hotline's own. Under
        // workspace reach the folder's wall keeps every tool inside the
        // teammate's own folder, which is in this desk's data folder.
        if reach == Reach::Machine && call.tool != "shell" && self.own_file(&home, call.path()) {
            return Err(hands::WORK_OWN_FILES.into());
        }
        let folder = (reach == Reach::Workspace).then(|| shown_folder(&home, &place));
        let mut held = Held {
            binding,
            id: work,
            // Decided below: until then nothing of the person's covers it.
            permit: work::Permit::Setting,
        };
        let journal = Journal::open(&self.remote.root)?;
        // Nothing is written for an ask the person has not allowed, so
        // asking costs this desk no record. An id already used is refused
        // before it can raise a card.
        if journal.known(id)? {
            return Err(hands::journal::RECORDED.into());
        }
        held.permit = self
            .permit(
                desk,
                who,
                &held.binding,
                id,
                &call,
                reach,
                folder.as_deref(),
            )
            .await?;
        journal.reserve(&OperationRecord {
            id,
            grant: &held.id,
            peer: desk,
            teammate: who,
            turn,
            action: call.tool,
            incoming: true,
        })?;
        // What ran is what Recent activity keeps, on this desk only.
        let shown = call.shown(folder.as_deref());
        journal.note(id, &shown.text, shown.directory.as_deref(), reach)?;
        #[cfg(test)]
        {
            let then = lock(&self.remote.access).work.admitted.clone();
            if let Some(then) = then {
                then();
            }
        }
        let pending = self.start(&held, desk, who, id, &call).inspect_err(|_| {
            let _ = journal.finish(id, "denied");
        })?;
        if pending.window.expired()
            || pending.stop.is_cancelled()
            || !self.holds(desk, who, &held)?
            // Ended, or run out, between being let through and here. One
            // that has started may finish after its time is over.
            || (held.permit == work::Permit::Allowance
                && !lock(&self.remote.access).work.allows(&held.id, reach))
        {
            journal.finish(id, "cancelled")?;
            return Err(DENIED.into());
        }
        let (state, answer) = self.run(&pending, &place, reach, &call).await;
        journal.finish(id, state)?;
        if !pending.lease.is_current()
            || pending.stop.is_cancelled()
            || !self.holds(desk, who, &held)?
        {
            return Err(DENIED.into());
        }
        let data = match answer? {
            Ok(output) => json!({"tool": call.tool, "output": output}),
            Err(error) => json!({"tool": call.tool, "error": error.to_string()}),
        };
        if data.to_string().len() > hands::RESULT_MAX {
            return Ok(hands::result(
                id,
                json!({"tool": call.tool, "error": hands::RESULT_TOO_LONG}),
            ));
        }
        Ok(hands::result(id, data))
    }

    /// Whether `path` under `home` is inside Hotline's own data folder,
    /// where the setting is kept. The deepest part of it that exists is
    /// resolved, so a link into the folder counts.
    fn own_file(&self, home: &Path, path: &str) -> bool {
        let Ok(own) = dunce::canonicalize(&self.remote.root) else {
            return true;
        };
        let mut at = home.join(path);
        loop {
            if let Ok(real) = dunce::canonicalize(&at) {
                return real.starts_with(&own);
            }
            if !at.pop() {
                return true;
            }
        }
    }

    /// Runs one call with the tools of this desk's own loop, as this
    /// desk's user, under the teammate's reach exactly as the loop runs
    /// them. Anywhere on this desk (`Machine`): paths are this desk's own,
    /// and a relative one, like a command, starts at the home folder.
    /// Walled (`Workspace`): `place` is the teammate's own folder, made
    /// here when it first runs; every file tool resolves inside it and
    /// refuses a path out of it, by `..`, an absolute path or a link, and a
    /// command runs in the loop's confined shell there. Stop, Never allow
    /// and the link closing end a command's whole process group. Returns
    /// the state for the journal, then what the tool answered or the
    /// sentence it failed with; the outer error is this desk refusing, not
    /// the tool.
    async fn run(
        &self,
        pending: &Pending<'_>,
        place: &Path,
        reach: Reach,
        call: &Call,
    ) -> (&'static str, Result<Result<Value, ToolError>, String>) {
        // A long answer is written where the teammate can read it: its
        // own folder, or the home folder.
        let overflow = match reach {
            Reach::Machine => place.to_path_buf(),
            Reach::Workspace => {
                if std::fs::create_dir_all(place).is_err() {
                    return ("failed", Err(NO_FOLDER.into()));
                }
                place.join(OVERFLOW)
            }
        };
        let Ok(workspace) = Workspace::open_with_capability(
            place.to_path_buf(),
            reach,
            overflow,
            &[],
            None,
            Some(pending.lease.clone()),
        ) else {
            return match reach {
                Reach::Machine => ("failed", Err("That desk has no home folder.".into())),
                Reach::Workspace => ("failed", Err(NO_FOLDER.into())),
            };
        };
        let args = Value::Object(call.args.clone());
        if call.tool != "shell" {
            let job = crate::tools::call_file_tool(&workspace, call.tool, args);
            let answer = tokio::select! {
                biased;
                () = self.route.cancelled() => return ("cancelled", Err(DENIED.into())),
                () = pending.stop.cancelled() => return ("cancelled", Err(DENIED.into())),
                answer = job => answer,
            };
            return match answer {
                Some(Ok(output)) => ("done", Ok(Ok(output))),
                Some(Err(error)) => ("failed", Ok(Err(error))),
                None => ("failed", Err(INVALID.into())),
            };
        }
        let mut args = call.args.clone();
        args.insert("timeout_seconds".into(), json!(call.seconds()));
        let Ok(args) = serde_json::from_value(Value::Object(args)) else {
            return ("failed", Err(INVALID.into()));
        };
        let stop = CancellationToken::new();
        let tail = OutputTail::default();
        let runner = RunCommand::new(workspace)
            .keeping_the_end(OUTPUT_MAX + 1)
            .with_plain_environment();
        let running = runner.run(args, stop.clone(), &tail);
        tokio::pin!(running);
        let outcome = tokio::select! {
            biased;
            () = self.route.cancelled() => { stop.cancel(); running.await }
            () = pending.stop.cancelled() => { stop.cancel(); running.await }
            outcome = &mut running => outcome,
        };
        let mut outcome = match outcome {
            Ok(outcome) => outcome,
            Err(error) => return ("failed", Ok(Err(error))),
        };
        let state = match outcome.state {
            CommandState::Succeeded | CommandState::Failed => "done",
            CommandState::TimedOut => "cancelled",
            CommandState::Cancelled => return ("cancelled", Err(DENIED.into())),
            // Its end could not be confirmed, so the record stays uncertain.
            CommandState::Interrupted => "uncertain",
        };
        outcome.output = ending(std::mem::take(&mut outcome.output));
        (state, Ok(outcome.answer().map(Value::from)))
    }
}

/// What a teammate may use here, unless the setting is Never allow: the
/// seven tools, named under `_meta.work`, less `shell` where this desk
/// cannot confine one to the teammate's folder; and while the setting is
/// Ask every time, who could answer its card now (`ask`).
fn listing(id: &str, work: bool, shell: bool, ask: Option<&str>) -> Value {
    let mut result = json!({"tools": []});
    if work {
        let tools: Vec<&str> = crate::tools::BUILTIN
            .iter()
            .copied()
            .filter(|tool| shell || *tool != "shell")
            .collect();
        result["_meta"] = json!({"work": {"tools": tools}});
        if let Some(ask) = ask {
            result["_meta"]["work"]["ask"] = json!(ask);
        }
    }
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

/// Whether a command may run here under `reach`: anywhere always; walled
/// only where this desk confines a shell as its own loop does (Seatbelt on
/// macOS, bubblewrap on Linux), and the loop offers no shell where it
/// cannot.
fn shell_offered(reach: Reach) -> bool {
    crate::tools::shell_available(reach).is_ok()
}

/// The teammate's folder as a card and Recent activity spell it: under
/// the home folder, from `~`.
fn shown_folder(home: &Path, folder: &Path) -> String {
    match folder.strip_prefix(home) {
        Ok(inside) => Path::new("~").join(inside).display().to_string(),
        Err(_) => folder.display().to_string(),
    }
}

/// The end of a command's output, cut on a character, with one line saying
/// so when the start was left out.
fn ending(output: String) -> String {
    if output.len() <= OUTPUT_MAX {
        return output;
    }
    let mut from = output.len() - OUTPUT_MAX;
    while !output.is_char_boundary(from) {
        from += 1;
    }
    format!(
        "[The start of the output was left out.]\n{}",
        &output[from..]
    )
}
