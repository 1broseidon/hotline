use super::*;

const PAUSE: Duration = Duration::from_secs(60);
const MAX_ACTIVE: usize = 8;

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
        Ok(lock(&self.remote.access)
            .load(&self.remote.root)
            .map_err(|_| DENIED)?
            .iter()
            .find(|g| g.binding == binding && g.view.desk_id == desk && g.view.persona_id == who)
            .cloned())
    }

    fn start(&self, grant: &DeskGrant, id: &str, input: &Input) -> Result<Pending<'_>, String> {
        let mut access = lock(&self.remote.access);
        if access.active.len() >= MAX_ACTIVE || access.active.contains_key(id) {
            return Err(BUSY.into());
        }
        if !access
            .load(&self.remote.root)?
            .iter()
            .any(|g| g.view == *grant)
        {
            return Err(DENIED.into());
        }
        let pending = grant.policy == DeskPolicy::Ask || matches!(input, Input::Preview { .. });
        let view = DeskOperation {
            id: id.into(),
            grant: grant.id.clone(),
            action: input.name().into(),
            path: input.path().into(),
            name: grant.name.clone(),
            desk_name: grant.desk_name.clone(),
            folder: grant.folder.clone(),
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
        let grant = self.granted(desk, who)?;
        if matches!(input, Input::List {}) {
            let Some(g) = grant else {
                return Ok(json!({"jsonrpc":"2.0","id":id,"result":{"tools":[]}}));
            };
            let project = Path::new(&g.view.folder)
                .file_name()
                .and_then(|p| p.to_str())
                .ok_or(DENIED)?;
            return Ok(
                json!({"jsonrpc":"2.0","id":id,"result":{"tools":hands::definitions(g.view.writable, g.view.preview && hands::preview::available()),
                "_meta":{"grant":g.view.id,"project":project,"policy":g.view.policy}}}),
            );
        }
        let grant = grant.ok_or(DENIED)?;
        if input.destination() != Some((target, &grant.view.id))
            || (!grant.view.writable && matches!(input, Input::Edit { .. }))
            || (!grant.view.preview && matches!(input, Input::Preview { .. }))
        {
            return Err(DENIED.into());
        }
        let journal = Journal::open(&self.remote.root)?;
        if let Input::Status { operation, .. } = &input {
            let state = journal
                .status(operation, desk, who, &grant.view.id)?
                .ok_or(DENIED)?;
            let running = lock(&self.remote.access).active.contains_key(operation);
            return Ok(hands::result(
                id,
                json!({"operation":operation,"state":if running{"running"}else{&state}}),
            ));
        }
        journal.reserve(&OperationRecord {
            id,
            grant: &grant.view.id,
            peer: desk,
            teammate: who,
            turn,
            action: input.name(),
            incoming: true,
        })?;
        let mut pending = self.start(&grant.view, id, &input).inspect_err(|_| {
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
            || self
                .granted(desk, who)?
                .is_none_or(|g| g.view != grant.view)
        {
            journal.finish(id, "cancelled")?;
            return Err(DENIED.into());
        }
        let caller = Caller {
            space: grant.binding.space.clone(),
            home_desk: desk.into(),
            teammate: who.into(),
        };
        let target = Target {
            desk: target.into(),
            grant: grant.view.id.clone(),
        };
        let scope = ProjectGrant {
            caller: caller.clone(),
            target: target.clone(),
            root: grant.view.folder.clone().into(),
            identity: grant.identity,
            writable: grant.view.writable,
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
            || self
                .granted(desk, who)?
                .is_none_or(|g| g.view != grant.view)
        {
            return Err(DENIED.into());
        }
        Ok(hands::result(id, result))
    }
}
