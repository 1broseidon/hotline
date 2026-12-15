use super::*;
use crate::tools::{CommandState, OutputTail, RunCommand, Workspace};

pub(super) const PAUSE: Duration = Duration::from_secs(60);
/// How long a teammate's card to work on this desk waits for the person,
/// who is often on a phone or away from the desk.
pub(super) const WORK_PAUSE: Duration = Duration::from_secs(300);
const MAX_ACTIVE: usize = 8;
/// The longest one command from another desk may run here.
const COMMAND_SECONDS: u64 = 120;
/// The most of a command's output that crosses the link: its end.
const OUTPUT_MAX: usize = 60 * 1024;
const NO_FOLDER: &str = "That folder is not on this desk.";

/// What an operation runs under: a saved folder grant, or this desk's
/// switch with the person's answer for this teammate.
enum Held {
    Folder(SavedGrant),
    /// `always` when the person's Always allow let it through, not a card.
    Work {
        binding: Binding,
        id: String,
        always: bool,
    },
}

impl Held {
    fn id(&self) -> &str {
        match self {
            Self::Folder(grant) => &grant.view.id,
            Self::Work { id, .. } => id,
        }
    }
}

struct Pending<'a> {
    remote: &'a Remote,
    id: String,
    stop: CancellationToken,
    lease: CapabilityLease,
    answer: Option<oneshot::Receiver<bool>>,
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

    fn granted(&self, desk: &str, who: &str) -> Result<Option<SavedGrant>, String> {
        let binding = self.current(desk, who)?;
        self.granted_under(&binding, desk, who)
    }

    fn granted_under(
        &self,
        binding: &Binding,
        desk: &str,
        who: &str,
    ) -> Result<Option<SavedGrant>, String> {
        Ok(lock(&self.remote.access)
            .load(&self.remote.root)
            .map_err(|_| DENIED)?
            .iter()
            .find(|g| g.binding == *binding && g.view.desk_id == desk && g.view.persona_id == who)
            .cloned())
    }

    /// Whether what the operation started under still stands.
    fn holds(&self, desk: &str, who: &str, held: &Held) -> Result<bool, String> {
        Ok(match held {
            Held::Folder(grant) => self
                .granted(desk, who)?
                .is_some_and(|g| g.view == grant.view),
            // Remove can land between the answer being read and the start:
            // work let through by Always allow needs its row still there.
            Held::Work {
                binding, always, ..
            } => {
                self.current(desk, who)? == *binding
                    && self.work_allowed(desk)
                    && (!*always || self.always(desk, who, binding))
            }
        })
    }

    /// Lists the operation as running here. One under a folder grant that
    /// asks, and every preview under one, waits for its own answer first.
    /// One under the switch was allowed before it got here.
    fn start(
        &self,
        held: &Held,
        desk: &str,
        who: &str,
        id: &str,
        input: &Input,
    ) -> Result<Pending<'_>, String> {
        let mut access = lock(&self.remote.access);
        if access.active.len() >= MAX_ACTIVE || access.active.contains_key(id) {
            return Err(BUSY.into());
        }
        let (pending, name, desk_name, folder) = match held {
            Held::Folder(grant) => {
                let grant = &grant.view;
                if !access
                    .load(&self.remote.root)?
                    .iter()
                    .any(|g| g.view == *grant)
                {
                    return Err(DENIED.into());
                }
                (
                    grant.policy == DeskPolicy::Ask || matches!(input, Input::Preview { .. }),
                    grant.name.clone(),
                    grant.desk_name.clone(),
                    grant.folder.clone(),
                )
            }
            Held::Work { .. } => {
                let (name, desk_name) = work::names(&self.remote.agents()?.log, desk, who);
                (false, name, desk_name, String::new())
            }
        };
        let view = DeskOperation {
            id: id.into(),
            grant: held.id().into(),
            action: input.name().into(),
            path: input.path().into(),
            name,
            desk_name,
            folder,
            detail: input.detail(),
            replacement: match input {
                Input::Edit { new_text, .. } => Some(new_text.clone()),
                _ => None,
            },
            pending,
        };
        let (tx, rx) = oneshot::channel();
        let window = ConsentWindow::new(PAUSE);
        let lease = CapabilityEpoch::default().lease();
        let stop = self.cancel.child_token();
        access.active.insert(
            id.into(),
            Running {
                view,
                window,
                answer: pending.then_some(tx),
                stop: stop.clone(),
                lease: lease.clone(),
                work: matches!(held, Held::Work { .. }),
            },
        );
        access.publish();
        Ok(Pending {
            remote: &self.remote,
            id: id.into(),
            stop,
            lease,
            answer: pending.then_some(rx),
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
        if request["method"] == "hotline/tools" {
            return self.space_tools(desk, who, request).await;
        }
        if home_pending(&self.remote.root) {
            return Err("Home is moving.".into());
        }
        if request["method"] == "hotline/computer" {
            return self.space_computer(desk, who, turn, request).await;
        }
        let request: hands::Message = serde_json::from_value(request).map_err(|_| INVALID)?;
        let input = request.read(target)?;
        let id = &request.id;
        let binding = self.current(desk, who)?;
        let grant = self.granted_under(&binding, desk, who)?;
        let work = work::id(&binding, who);
        if matches!(input, Input::List {}) {
            return self.listing(id, grant.as_ref(), self.work_allowed(desk).then_some(&work));
        }
        let wanted = input.destination().map(|(_, grant)| grant);
        let mut held = match grant {
            Some(g) if wanted == Some(g.view.id.as_str()) => {
                if (!g.view.writable && matches!(input, Input::Edit { .. }))
                    || (!g.view.preview && matches!(input, Input::Preview { .. }))
                    || matches!(input, Input::Run { .. })
                {
                    return Err(DENIED.into());
                }
                Held::Folder(g)
            }
            // The id alone grants nothing: the switch, then the person's
            // answer for this teammate, decide below.
            _ if wanted == Some(work.as_str()) && self.takes_work(desk) => {
                if !self.work_allowed(desk) {
                    return Err(hands::WORK_OFF.into());
                }
                if matches!(input, Input::Preview { .. }) && !hands::preview::available() {
                    return Err(DENIED.into());
                }
                Held::Work {
                    binding,
                    id: work,
                    always: false,
                }
            }
            _ => return Err(DENIED.into()),
        };
        let journal = Journal::open(&self.remote.root)?;
        if let Input::Status { operation, .. } = &input {
            let state = journal
                .status(operation, desk, who, held.id())?
                .ok_or(DENIED)?;
            let running = lock(&self.remote.access).active.contains_key(operation);
            return Ok(hands::result(
                id,
                json!({"operation":operation,"state":if running{"running"}else{&state}}),
            ));
        }
        let action = input.name();
        let record = |grant| OperationRecord {
            id,
            grant,
            peer: desk,
            teammate: who,
            turn,
            action,
            incoming: true,
        };
        if let Held::Work {
            binding, always, ..
        } = &mut held
        {
            // Nothing is written for an ask the person has not allowed, so
            // asking costs this desk no record. An id already used is
            // refused before it can raise a card.
            // The switch and the Always allowed list are files here: no
            // file action from another desk reads or changes them.
            if !matches!(input, Input::Run { .. })
                && self.own_file(&self.remote.work_home()?, input.path())
            {
                return Err(hands::WORK_OWN_FILES.into());
            }
            if journal.known(id)? {
                return Err(hands::journal::RECORDED.into());
            }
            *always = self.permit(desk, who, binding, id, &input).await?;
            journal.reserve(&record(held.id()))?;
            // What the card showed is what Recent activity keeps, on this
            // desk only.
            let (text, directory) = match &input {
                Input::Run {
                    command, directory, ..
                } => (command.as_str(), directory.as_deref()),
                other => (other.path(), None),
            };
            journal.note(id, text, directory)?;
            #[cfg(test)]
            {
                let then = lock(&self.remote.access).work.admitted.clone();
                if let Some(then) = then {
                    then();
                }
            }
        } else {
            journal.reserve(&record(held.id()))?;
        }
        let mut pending = self.start(&held, desk, who, id, &input).inspect_err(|_| {
            let _ = journal.finish(id, "denied");
        })?;
        if let Some(answer) = pending.answer.take() {
            let approved = tokio::select! {
                biased;
                ()=self.route.cancelled()=>false,
                ()=pending.stop.cancelled()=>false,
                () = pending.window.wait() => false,
                decision = answer => matches!(decision, Ok(true))
            };
            if !approved {
                journal.finish(id, "denied")?;
                return Err(DENIED.into());
            }
        }
        if pending.window.expired()
            || pending.stop.is_cancelled()
            || !self.holds(desk, who, &held)?
        {
            journal.finish(id, "cancelled")?;
            return Err(DENIED.into());
        }
        let target = Target {
            desk: target.into(),
            grant: held.id().to_string(),
        };
        if let Input::Run {
            command, directory, ..
        } = &input
        {
            let (state, output) = self.run(&pending, command, directory.as_deref()).await;
            journal.finish(id, state)?;
            let text = output?;
            if !pending.lease.is_current() || !self.holds(desk, who, &held)? {
                return Err(DENIED.into());
            }
            let receipt = crate::tools::desk::Receipt {
                target,
                path: String::new(),
                text: Some(text),
            };
            return Ok(hands::result(id, json!(receipt)));
        }
        let (space, root, identity, writable) = match &held {
            Held::Folder(grant) => (
                grant.binding.space.clone(),
                PathBuf::from(&grant.view.folder),
                grant.identity.clone(),
                grant.view.writable,
            ),
            // The same file tools, with the home folder as their root.
            Held::Work { binding, .. } => {
                let home = self.remote.work_home()?;

                let identity = crate::tools::path_identity(&home).ok_or(NO_FOLDER)?;
                (binding.space.clone(), home, identity, true)
            }
        };
        let caller = Caller {
            space,
            home_desk: desk.into(),
            teammate: who.into(),
        };
        let scope = ProjectGrant {
            caller: caller.clone(),
            target: target.clone(),
            root,
            identity,
            writable,
            lease: pending.lease.clone(),
        };
        let preview = matches!(input, Input::Preview { .. });
        let write = matches!(input, Input::Edit { .. });
        let req = Request {
            target,
            path: input.path().to_owned(),
            action: input.project_action()?,
        };
        let window = pending.window;
        let mutations = lock(&self.remote.access).mutations.clone();
        let job = tokio::task::spawn_blocking(move || {
            let _serial = write.then(|| lock(&mutations));
            // A blocked worker can wake long after the person tapped Allow.
            if window.expired() {
                return Err(crate::tools::ToolError::permission_denied(DENIED));
            }
            scope.apply(&caller, req)
        });
        let receipt = tokio::select! {
            biased;
            ()=self.route.cancelled()=>return Err(DENIED.into()),
            ()=pending.stop.cancelled()=>return Err(DENIED.into()),
            result=tokio::time::timeout(Duration::from_secs(10),job)=>result.map_err(|_|BUSY)?.map_err(|_|BUSY)?
        };
        let Ok(receipt) = receipt else {
            journal.finish(id, "failed")?;
            return Err(
                "The desk could not complete the action. Check the folder and file contents."
                    .into(),
            );
        };
        let result = if preview {
            let source = receipt.text.as_deref().ok_or(INVALID)?;
            let rendered = tokio::select! {
                biased;
                () = self.route.cancelled() => Err(DENIED.to_owned()),
                () = pending.stop.cancelled() => Err(DENIED.to_owned()),
                result = hands::preview::render(source) => result,
            };
            let jpeg = rendered.inspect_err(|_| {
                let _ = journal.finish(id, "failed");
            })?;
            json!({"target":receipt.target,"path":receipt.path,
                "jpeg":base64::engine::general_purpose::STANDARD.encode(jpeg)})
        } else {
            json!(receipt)
        };
        journal.finish(id, "done")?;
        if !pending.lease.is_current()
            || pending.stop.is_cancelled()
            || !self.holds(desk, who, &held)?
        {
            return Err(DENIED.into());
        }
        Ok(hands::result(id, result))
    }

    /// Whether `path` under `home` is inside Hotline's own data folder,
    /// where the switch and the Always allowed list are kept. The deepest
    /// part of it that exists is resolved, so a link into the folder counts.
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

    /// What this teammate may use here: its folder grant, if one was saved,
    /// and the whole computer while the switch is on. The whole computer is
    /// said only to a desk that knows the word, under `_meta.work`.
    fn listing(
        &self,
        id: &str,
        grant: Option<&SavedGrant>,
        work: Option<&String>,
    ) -> Result<Value, String> {
        let mut meta = serde_json::Map::new();
        let mut tools = Vec::new();
        if let Some(g) = grant {
            let project = Path::new(&g.view.folder)
                .file_name()
                .and_then(|p| p.to_str())
                .ok_or(DENIED)?;
            tools = hands::definitions(
                g.view.writable,
                g.view.preview && hands::preview::available(),
                false,
            );
            meta.insert("grant".into(), json!(g.view.id));
            meta.insert("project".into(), json!(project));
            meta.insert("policy".into(), json!(g.view.policy));
        }
        if let Some(work) = work {
            let names: Vec<Value> = hands::definitions(true, hands::preview::available(), true)
                .into_iter()
                .map(|mut tool| tool["name"].take())
                .collect();
            meta.insert("work".into(), json!({"grant": work, "tools": names}));
        }
        let mut result = json!({"tools": tools});
        if !meta.is_empty() {
            result["_meta"] = Value::Object(meta);
        }
        Ok(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }

    /// Runs one command line as this desk's user, in the home folder or
    /// the directory the teammate named. Stop, the switch going off, the
    /// teammate's removal and the link closing all end its whole process
    /// group. Returns the state for the journal, which keeps that a command
    /// ran and never the line or its output.
    async fn run(
        &self,
        pending: &Pending<'_>,
        command: &str,
        directory: Option<&str>,
    ) -> (&'static str, Result<String, String>) {
        let failed = |why: &str| ("failed", Err(why.to_string()));
        let home = match self.remote.work_home() {
            Ok(home) => home,
            Err(why) => return failed(&why),
        };
        let folder = match directory {
            None | Some("~") => home,
            Some(named) => home.join(named.strip_prefix("~/").unwrap_or(named)),
        };
        let Some(folder) = dunce::canonicalize(&folder)
            .ok()
            .filter(|folder| folder.is_dir())
        else {
            return failed(NO_FOLDER);
        };
        let Ok(workspace) = Workspace::open_with_capability(
            folder.clone(),
            crate::contract::Reach::Machine,
            folder,
            &[],
            None,
            Some(pending.lease.clone()),
        ) else {
            return failed(NO_FOLDER);
        };
        let Ok(args) = serde_json::from_value(json!({
            "command": command, "timeout_seconds": COMMAND_SECONDS,
        })) else {
            return failed(INVALID);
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
        let Ok(outcome) = outcome else {
            return failed("The command could not start on that desk.");
        };
        match outcome.state {
            CommandState::Succeeded | CommandState::Failed => ("done", Ok(ending(outcome.output))),
            // Two minutes passed: the teammate reads what it printed so far.
            CommandState::TimedOut => ("cancelled", Ok(ending(outcome.output))),
            CommandState::Cancelled => ("cancelled", Err(DENIED.into())),
            // Its end could not be confirmed, so the record stays uncertain.
            CommandState::Interrupted => ("uncertain", Err(DENIED.into())),
        }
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
